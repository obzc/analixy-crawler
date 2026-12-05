//! Sürüm kontrolü: sitedeki `latest.json` okunur, yalnızca haber verilir.
//! İndirme ve kurulum kullanıcıya bırakılır.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// İndirme sayfası sabittir; manifestten adres alınmaz.
pub const SITE: &str = "https://obzc.github.io/analixy-crawler/";
const MANIFEST: &str = "https://obzc.github.io/analixy-crawler/latest.json";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

/// Manifestteki sürüm `current`tan yeniyse onu döndürür.
fn newer(manifest: &str, current: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let latest = json.get("version")?.as_str()?;
    (parse(latest)? > parse(current)?).then(|| latest.to_owned())
}

async fn fetch(url: &str) -> reqwest::Result<String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("AnalixyCrawler/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await
}

/// Arka planda bir kez kontrol eder. Ağ hataları sessizce yok sayılır.
/// `ANALIXY_UPDATE_URL` deneme için manifest adresini değiştirir.
pub fn check(ctx: egui::Context) -> Receiver<String> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let url = std::env::var("ANALIXY_UPDATE_URL").unwrap_or_else(|_| MANIFEST.to_owned());
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        if let Ok(body) = runtime.block_on(fetch(&url))
            && let Some(version) = newer(&body, CURRENT)
            && sender.send(version).is_ok()
        {
            ctx.request_repaint();
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_newer_versions() {
        let manifest = |v: &str| format!(r#"{{"version":"{v}"}}"#);
        let check = |v: &str| newer(&manifest(v), "0.9.0");
        assert_eq!(check("0.10.0").as_deref(), Some("0.10.0"));
        assert_eq!(check("1.0.0").as_deref(), Some("1.0.0"));
        assert_eq!(check("0.9.0"), None);
        assert_eq!(check("0.8.9"), None);
    }

    #[test]
    fn ignores_malformed_manifests() {
        for body in [
            "",
            "<html>404</html>",
            "{}",
            r#"{"version":"2"}"#,
            r#"{"version":"2.0.0-beta"}"#,
            r#"{"version":"2.0.0.1"}"#,
        ] {
            assert_eq!(newer(body, "0.1.0"), None, "{body}");
        }
    }
}
