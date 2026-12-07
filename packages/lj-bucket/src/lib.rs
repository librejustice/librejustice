//! The buckets: the files no query reads, kept in S3-compatible object storage. The archive keeps
//! what was read from a source, the cache what its source serves again. Every object is
//! compressed: a format that compresses itself as it came, anything else by zstd under `.zst`.

use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::TryStreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path;
use object_store::signer::{SignedUrlOptions, Signer};
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, WriteMultipart};
use percent_encoding::percent_decode_str;
use quick_xml::events::Event;
use quick_xml::Reader;
use reqwest::Method;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub use object_store::{Error, Result};

pub mod key;

/// Where the buckets are, and the key that opens them.
#[derive(Debug, Clone)]
pub struct Config {
    pub endpoint: String,
    pub region: String,
    /// The files as their sources served them, and what was read from them.
    pub archive: String,
    /// What a source serves again: stagings, rollback rows, bulk stocks.
    pub cache: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Clone)]
pub struct Bucket {
    store: Arc<AmazonS3>,
    http: reqwest::Client,
}

/// A part of a file put by [`Bucket::put_file`]: S3 takes 10,000 parts at most, 640 GB.
const PART: usize = 64 << 20;

impl Bucket {
    pub fn archive(config: &Config) -> Result<Self> {
        Self::open(config, &config.archive)
    }

    pub fn cache(config: &Config) -> Result<Self> {
        Self::open(config, &config.cache)
    }

    fn open(config: &Config, bucket: &str) -> Result<Self> {
        let store = AmazonS3Builder::new()
            .with_endpoint(&config.endpoint)
            .with_region(&config.region)
            .with_bucket_name(bucket)
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
            .build()?;
        Ok(Self {
            store: Arc::new(store),
            http: reqwest::Client::new(),
        })
    }

    /// The object at `key`, `None` when there is none.
    pub async fn get(&self, key: &str) -> Result<Option<Bytes>> {
        match self.store.get(&Path::from(key)).await {
            Ok(object) => object.bytes().await.map(Some),
            Err(Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The first `len` bytes of the object at `key`, all of it when it is shorter.
    pub async fn get_head(&self, key: &str, len: u64) -> Result<Bytes> {
        self.store.get_range(&Path::from(key), 0..len).await
    }

    pub async fn contains(&self, key: &str) -> Result<bool> {
        match self.store.head(&Path::from(key)).await {
            Ok(_) => Ok(true),
            Err(Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The keys under `prefix`, each as it was put: a listing names an object by its stored key,
    /// which percent-encodes what [`Path::from`] encodes.
    pub async fn keys(&self, prefix: &str) -> Result<Vec<String>> {
        let stored: Vec<Path> = self
            .store
            .list(Some(&Path::from(prefix)))
            .map_ok(|meta| meta.location)
            .try_collect()
            .await?;
        stored
            .iter()
            .map(|path| {
                percent_decode_str(path.as_ref())
                    .decode_utf8()
                    .map(|key| key.into_owned())
                    .map_err(|e| Error::Generic {
                        store: "lj-bucket",
                        source: Box::new(e),
                    })
            })
            .collect()
    }

    /// Puts bytes already [`compressed`], and refuses any other.
    pub async fn put(&self, key: &str, bytes: impl Into<Bytes>) -> Result<()> {
        let bytes = bytes.into();
        if !compressed(&bytes) {
            let head = &bytes[..bytes.len().min(8)];
            return Err(refused(format!(
                "{key}: bytes starting {head:02x?} are neither zstd nor a format that compresses itself, put them with put_zstd"
            )));
        }
        self.store
            .put(&Path::from(key), PutPayload::from(bytes))
            .await
            .map(drop)
    }

    /// Puts `bytes` compressed by zstd at `key`, which ends in `.zst`.
    pub async fn put_zstd(&self, key: &str, bytes: &[u8]) -> Result<()> {
        if !key.ends_with(ZST) {
            return Err(refused(format!("{key}: a zstd object's key ends in {ZST}")));
        }
        let packed = zstd::encode_all(bytes, zstd::DEFAULT_COMPRESSION_LEVEL).map_err(io)?;
        self.put(key, packed).await
    }

    /// Puts `bytes` as they came when [`compressed`], else by zstd at `<key>.zst`; the key written.
    pub async fn put_compressed(&self, key: &str, bytes: &[u8]) -> Result<String> {
        if compressed(bytes) {
            self.put(key, bytes.to_vec()).await?;
            return Ok(key.to_string());
        }
        let key = format!("{key}{ZST}");
        self.put_zstd(&key, bytes).await?;
        Ok(key)
    }

    /// The object [`Bucket::put_zstd`] left at `key`, decompressed, `None` when there is none.
    pub async fn get_zstd(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let Some(packed) = self.get(key).await? else {
            return Ok(None);
        };
        zstd::decode_all(&*packed).map(Some).map_err(io)
    }

    /// Deletes the object at `key`, if there is one. A versioned bucket keeps its versions.
    pub async fn delete(&self, key: &str) -> Result<()> {
        match self.store.delete(&Path::from(key)).await {
            Ok(()) | Err(Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Deletes every version of the object at `key`, the current one and those a versioned
    /// bucket keeps, and the markers of its deletes.
    pub async fn delete_every_version(&self, key: &str) -> Result<()> {
        let list = SignedUrlOptions::default().with_query([("versions", ""), ("prefix", key)]);
        let xml = self
            .signed(Method::GET, &Path::default(), &list)
            .await?
            .text()
            .await;
        let listing = parse_versions(&xml.map_err(http)?)?;
        if listing.truncated {
            return Err(refused(format!(
                "{key}: more versions than one listing holds"
            )));
        }
        let path = Path::from(key);
        for (_, version) in listing.versions.iter().filter(|(k, _)| k == key) {
            let one = SignedUrlOptions::default().with_query([("versionId", version.as_str())]);
            self.signed(Method::DELETE, &path, &one).await?;
        }
        Ok(())
    }

    async fn signed(
        &self,
        method: Method,
        path: &Path,
        options: &SignedUrlOptions,
    ) -> Result<reqwest::Response> {
        let url = self
            .store
            .signed_url_opts(method.clone(), path, Duration::from_secs(300), options)
            .await?;
        self.http
            .request(method, url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http)
    }

    /// Puts the file at `path`, read in parts, which [`compressed`] must hold.
    pub async fn put_file(&self, key: &str, path: &FsPath) -> Result<()> {
        let mut file = tokio::fs::File::open(path).await.map_err(io)?;
        let mut head = [0u8; 8];
        let n = file.read(&mut head).await.map_err(io)?;
        if !compressed(&head[..n]) {
            return Err(refused(format!(
                "{key}: {} is neither zstd nor a format that compresses itself",
                path.display()
            )));
        }
        let upload = self.store.put_multipart(&Path::from(key)).await?;
        let mut writer = WriteMultipart::new_with_chunk_size(upload, PART);
        writer.write(&head[..n]);
        let mut buf = vec![0u8; 8 << 20];
        loop {
            let n = file.read(&mut buf).await.map_err(io)?;
            if n == 0 {
                break;
            }
            writer.wait_for_capacity(4).await?;
            writer.write(&buf[..n]);
        }
        writer.finish().await.map(drop)
    }

    /// Writes the object at `key` to `path`, through a file beside it renamed once whole; `false`
    /// when there is none.
    pub async fn get_file(&self, key: &str, path: &FsPath) -> Result<bool> {
        let object = match self.store.get(&Path::from(key)).await {
            Ok(object) => object,
            Err(Error::NotFound { .. }) => return Ok(false),
            Err(e) => return Err(e),
        };
        let part = path.with_extension("part");
        let mut file = tokio::fs::File::create(&part).await.map_err(io)?;
        let mut stream = object.into_stream();
        while let Some(chunk) = stream.try_next().await? {
            file.write_all(&chunk).await.map_err(io)?;
        }
        file.sync_all().await.map_err(io)?;
        tokio::fs::rename(&part, path).await.map_err(io)?;
        Ok(true)
    }

    /// The size of the object at `key`, `None` when there is none.
    pub async fn size(&self, key: &str) -> Result<Option<u64>> {
        match self.store.head(&Path::from(key)).await {
            Ok(meta) => Ok(Some(meta.size)),
            Err(Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

struct Versions {
    /// Each version and delete marker, as its key and its id.
    versions: Vec<(String, String)>,
    truncated: bool,
}

fn parse_versions(xml: &str) -> Result<Versions> {
    let mut reader = Reader::from_str(xml);
    let (mut versions, mut truncated) = (Vec::new(), false);
    let (mut field, mut key, mut id) = (Vec::new(), String::new(), String::new());
    loop {
        match reader
            .read_event()
            .map_err(|e| refused(format!("versions listing: {e}")))?
        {
            Event::Start(e) => field = e.local_name().as_ref().to_vec(),
            Event::Text(t) => {
                let text = t
                    .decode()
                    .map_err(|e| refused(format!("versions listing: {e}")))?;
                match field.as_slice() {
                    b"Key" => key.push_str(&text),
                    b"VersionId" => id.push_str(&text),
                    b"IsTruncated" => truncated = text.trim() == "true",
                    _ => {}
                }
            }
            Event::GeneralRef(r) if field.as_slice() == b"Key" => {
                let entity = format!("&{};", String::from_utf8_lossy(r.as_ref()));
                let text = quick_xml::escape::unescape(&entity)
                    .map_err(|e| refused(format!("versions listing: {e}")))?;
                key.push_str(&text);
            }
            Event::End(e) => {
                if matches!(e.local_name().as_ref(), b"Version" | b"DeleteMarker") {
                    versions.push((std::mem::take(&mut key), std::mem::take(&mut id)));
                }
                field.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(Versions {
        versions,
        truncated,
    })
}

const ZST: &str = ".zst";

/// Whether `bytes` are zstd or a format that compresses itself: PDF, zip (docx, odt), gzip, Unix
/// `compress`, JPEG, PNG.
pub fn compressed(bytes: &[u8]) -> bool {
    const MAGIC: [&[u8]; 7] = [
        b"\x28\xb5\x2f\xfd",
        b"%PDF",
        b"PK\x03\x04",
        b"\x1f\x8b",
        b"\x1f\x9d",
        b"\xff\xd8\xff",
        b"\x89PNG\r\n\x1a\n",
    ];
    MAGIC.iter().any(|magic| bytes.starts_with(magic))
}

fn refused(why: String) -> Error {
    Error::Generic {
        store: "lj-bucket",
        source: why.into(),
    }
}

fn http(e: reqwest::Error) -> Error {
    Error::Generic {
        store: "lj-bucket",
        source: Box::new(e),
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Generic {
        store: "lj-bucket",
        source: Box::new(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{compressed, parse_versions};

    #[test]
    fn a_versions_listing_gives_each_version_and_delete_marker_by_its_key() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListVersionsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>librejustice</Name><Prefix>amf/a&amp;b.pdf</Prefix><IsTruncated>false</IsTruncated>
  <Version><Key>amf/a&amp;b.pdf</Key><VersionId>v2</VersionId><IsLatest>false</IsLatest><Owner><ID>o</ID></Owner></Version>
  <DeleteMarker><Key>amf/a&amp;b.pdf</Key><VersionId>m1</VersionId><IsLatest>true</IsLatest></DeleteMarker>
  <Version><Key>amf/a&amp;b.pdf.ocr.json.zst</Key><VersionId>null</VersionId></Version>
</ListVersionsResult>"#;
        let listing = parse_versions(xml).unwrap();
        assert!(!listing.truncated);
        assert_eq!(
            listing.versions,
            [
                ("amf/a&b.pdf".to_string(), "v2".to_string()),
                ("amf/a&b.pdf".to_string(), "m1".to_string()),
                ("amf/a&b.pdf.ocr.json.zst".to_string(), "null".to_string()),
            ]
        );
    }

    #[test]
    fn the_formats_the_bucket_holds_are_compressed_and_text_a_word_97_file_or_a_tar_is_not() {
        let zstd = zstd::encode_all(&b"# JORT"[..], 3).unwrap();
        for bytes in [
            &zstd[..],
            b"%PDF-1.7",
            b"PK\x03\x04\x14\x00",
            b"\x1f\x8b\x08\x00",
            b"\x1f\x9d\x90\x41",
            b"\xff\xd8\xff\xe0",
            b"\x89PNG\r\n\x1a\n\x00",
        ] {
            assert!(compressed(bytes), "{bytes:02x?}");
        }
        for bytes in [
            &b"<!-- page 1 -->"[..],
            b"<!DOCTYPE html>",
            b"https://juricaf.org/arret/X",
            b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1",
            b"AN_2025087.tar\x00\x00",
            b"",
        ] {
            assert!(!compressed(bytes), "{bytes:02x?}");
        }
    }
}
