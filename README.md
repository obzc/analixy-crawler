# Analixy Crawler

Rust ile yazılmış, tamamen yerel çalışan masaüstü SEO denetim uygulaması (egui). Hesap, telemetri
ve bulut entegrasyonu yoktur; yalnızca taranan siteye istek atılır.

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
