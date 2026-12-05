# Analixy Crawler — Faz 1 uygulama planı

Tek Cargo projesi; çekirdek (`crawler`, `audit`, `storage`, `export`) egui'den bağımsız.

1. Depolama: SQLite (WAL) + `PRAGMA user_version` migration; kalıcı kuyruk.
2. Tarayıcı: URL normalizasyonu, kapsam, robots.txt, hız sınırı, elle yönlendirme, sitemap.
3. Analiz: sayfa kuralları tarama sırasında, site geneli kurallar tarama sonunda.
4. Export: tablo ile aynı sorguyu kullanan CSV; kırık link raporu.
5. Arayüz: egui/eframe, egui_extras sanal tablo, arka plan okuma iş parçacığı.
6. Doğrulama: yerel test sitesi, testler, fmt/clippy, 100.000 satırlık ölçüm.

## Kararlar
- Her yönlendirme adımı ayrı bir kuyruk kaydıdır: aynı URL iki kez istenmez; zincir kayıtlardan kurulur.
- `url_grid`, tablo sıralama/filtre için okuma modelidir; asıl kayıtlar spesifikasyondaki tablolardadır.
- Site modunda sitemap/ek liste adresleri, link kuyruğu boşalınca eklenir (URL limitini önce link keşfi kullanır).
- Yalnızca kapsam içi adresler istenir. Dış bağlantılar kaydedilir, istek atılmaz.
