//! The bucket: the files no query reads, kept in S3-compatible object storage. Every object is
//! compressed: a format that compresses itself as it came, anything else by zstd under `.zst`.

use std::sync::Arc;

use bytes::Bytes;
use futures::TryStreamExt;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use percent_encoding::percent_decode_str;

pub use object_store::{Error, Result};

pub mod key;

/// Where the bucket is, and the key that opens it.
#[derive(Debug, Clone)]
pub struct Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Clone)]
pub struct Bucket {
    store: Arc<AmazonS3>,
}

impl Bucket {
    pub fn new(config: &Config) -> Result<Self> {
        let store = AmazonS3Builder::new()
            .with_endpoint(&config.endpoint)
            .with_region(&config.region)
            .with_bucket_name(&config.bucket)
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
            .build()?;
        Ok(Self {
            store: Arc::new(store),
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

    /// Deletes the object at `key`, if there is one.
    pub async fn delete(&self, key: &str) -> Result<()> {
        match self.store.delete(&Path::from(key)).await {
            Ok(()) | Err(Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }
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

fn io(e: std::io::Error) -> Error {
    Error::Generic {
        store: "lj-bucket",
        source: Box::new(e),
    }
}

#[cfg(test)]
mod tests {
    use super::compressed;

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
