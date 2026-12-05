# Analixy Crawler

Rust ile yazılmış, tamamen yerel çalışan masaüstü SEO denetim uygulaması (egui). Hesap, telemetri
ve bulut entegrasyonu yoktur; taranan site dışında tek istek sürüm kontrolüdür: açılışta
`https://obzc.github.io/analixy-crawler/latest.json` okunur. Kenar çubuğundaki "Check for updates" ile kapatılır.

## Çalıştırma

```sh
cargo run --release
```

Veriler: macOS `~/Library/Application Support/AnalixyCrawler`, Windows `%APPDATA%\AnalixyCrawler`,
Linux `~/.local/share/analixy-crawler`. `ANALIXY_DATA_DIR` ile değiştirilebilir.

## Deneme

```sh
cargo run --example test_site     # http://127.0.0.1:8765/
cargo run --release               # başka terminalde; bu adresi tarayın
```

## Doğrulama

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
ANALIXY_SHOTS=/tmp/shots cargo test --test ui     # arayüz ekran görüntüleri (dizin önceden oluşmalı)
cargo test --release --test perf -- --ignored --nocapture   # 100.000 URL ölçümü
```

## Yapı

`src/crawler` (kuyruk, HTTP, kapsam, robots, hız, sitemap) · `src/audit` (çıkarım ve kurallar) ·
`src/storage` (migration, yazma, sorgular) · `src/export.rs` · `src/ui`. Çekirdek egui'ye bağlı
değildir; `crawler::run` arayüzsüz çağrılabilir.

## Davranış notları ve sınırlar

- Yalnızca kapsam içi adresler istenir; dış linkler kaydedilir ama kontrol edilmez.
- `nofollow` linkler de takip edilir (`rel` değeri kaydedilir). JavaScript çalıştırılmaz.
- Kırık link, yinelenen, derinlik, gelen link, sitemap ve yetim bulguları tarama bitince (veya iptalde) hesaplanır.
- İndexlenebilirlik yalnızca taranan yanıta göredir; Google'ın indeks durumu değildir.
- robots.txt 5xx/ağ hatası verirse o host engelli sayılır (RFC 9309). `Crawl-delay` uygulanmaz.
- İptal edilen tarama sürdürülemez; kısmi sonuçları açılır. Duraklatılan/yarıda kalan sürdürülür.
- HTML konumu CSS benzeri öğe yoludur; satır numarası yoktur.
- URL ayrıntısı en fazla 2000 gelen ve 2000 giden link gösterir.

Plan: `docs/PLAN.md` · Sonraki fazlar: `docs/BACKLOG.md`

## Yeni sürüm yayınlama

1. `Cargo.toml` içindeki `version` değerini artırın, `cargo check` ile `Cargo.lock` güncellensin, commit'leyip push edin.
2. Aynı numarayla etiket gönderin: `git tag v0.2.0 && git push origin v0.2.0`.

`release.yml` paketleri derleyip GitHub Releases'e yükler, ardından `pages.yml` `web/` klasörünü
`latest.json` ile birlikte yayınlar. `web/` değişiklikleri push edilince site de güncellenir.

İlk kurulumda bir kez: depo herkese açık olmalı; Settings → Pages → Source "GitHub Actions";
site `https://obzc.github.io/analixy-crawler/` adresinde yayınlanır.

Güncelleme bildirimini yerelde denemek için: `ANALIXY_UPDATE_URL=<manifest adresi> cargo run --release`.

## Paketleme (macOS'ta çalıştırılır)

```sh
./packaging/macos.sh     # universal (Apple Silicon + Intel) DMG
./packaging/windows.sh   # Windows x64 kurulum dosyası + taşınabilir zip
```

Çıktılar `dist/` klasörüne yazılır. Gereksinimler: `brew install mingw-w64 makensis`,
`rustup target add x86_64-apple-darwin x86_64-pc-windows-gnu`.

macOS paketini noter onaylı (notarized) üretmek için "Developer ID Application" sertifikası ve
`notarytool` profili gerekir: `SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=… ./packaging/macos.sh`.
Windows paketi imzasızdır.

## Lisans

[GPL-3.0-or-later](LICENSE). "Analixy" adı ve logosu bu lisansa dahil değildir; değiştirilmiş
sürümler farklı ad ve logo kullanmalıdır.
