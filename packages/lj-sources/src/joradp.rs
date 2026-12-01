//! Algeria's Journal officiel on joradp.dz, each issue's file at a path its edition, year and number make.

use std::time::Duration;

use crate::error::Result;
use crate::publisher::PacedClient;

/// The bare host, which answers where www.joradp.dz does not.
const FILES: &str = "https://joradp.dz/FTP";
const PACE: Duration = Duration::from_secs(10);

pub struct JoradpClient {
    paced: PacedClient,
}

pub fn pdf_url(language: &str, year: i32, number: u32) -> String {
    let (folder, letter) = match language {
        "ar" => ("jo-arabe", 'A'),
        _ => ("jo-francais", 'F'),
    };
    format!("{FILES}/{folder}/{year}/{letter}{year}{number:03}.pdf")
}

impl JoradpClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "joradp.dz")?.paced(PACE),
        })
    }

    /// The issue's file, `None` when the site answers 404.
    pub async fn pdf(&self, language: &str, year: i32, number: u32) -> Result<Option<Vec<u8>>> {
        let url = pdf_url(language, year, number);
        let body = self.paced.send_found(|| self.paced.http.get(&url)).await?;
        Ok(body.and_then(|b| crate::pdf::served(&url, b)))
    }
}
