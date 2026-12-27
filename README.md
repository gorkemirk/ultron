# Ultron

Windows 11 için sesli yapay zeka asistanı. Ekranın üst ortasında bir ışık olarak yaşar: "Ultron"
dersin, açılır, konuşursun; sana sesle ve yazıyla cevap verir, istersen bilgisayarını senin yerine
kullanır. Tek exe'dir, kurulum gerektirmez.

> Erken sürüm (0.2.0). Birim testleri geçiyor, ama gerçek bilgisayarlarda henüz az denendi.

## Neler yapar

- **Arka planda bekler.** Windows ile birlikte sessizce başlar, uyandırma sözüyle ya da
  `Ctrl+Alt+Space` ile açılır. Varsayılan sözler "Ultron", "Hey Ultron" ve "Ultron uyan";
  ayarlardan değiştirilebilir. Uyandırma sözü bilgisayarında tanınır; ses o ana kadar dışarı çıkmaz.
- **Sesli sohbet.** Gemini Live ya da OpenAI ile canlı konuşma. Canlı ses kullanılamıyorsa yerel
  ses tanıma ve Windows'un Türkçe sesiyle devam eder.
- **Ekranı görür ve kullanır.** Pencereleri, düğmeleri ve ekrandaki yazıları okur; tıklar, yazar,
  uygulama açar. Birden çok ekranı tanır: "Not Defteri'ni soldaki ekrana taşı" gibi.
- **Riskli işte sorar.** Kalıcı silme, mesaj gönderme, ödeme, kapatma gibi işlemler senin gerçek
  tıklaman ya da tuşun olmadan yapılmaz. `Esc`'e iki kez basmak her şeyi durdurur.

## Başlarken

1. [Releases](https://github.com/gorkemirk/ultron/releases) sayfasından `ultron.exe`'yi indir, kalıcı bir klasöre koy ve çalıştır.
   Exe imzalı değil; Windows uyarı gösterirse "Ek bilgi → Yine de çalıştır" de.
2. Açılan pencereden bir hesap bağla:

| Hesap | Yazılı sohbet ve bilgisayar kullanımı | Canlı ses |
|---|---|---|
| Gemini API anahtarı ([AI Studio](https://aistudio.google.com/apikey)) | ✔ | ✔ |
| OpenAI API anahtarı | ✔ | ✔ |
| ChatGPT hesabı (Plus/Pro) | ✔ | yerel ses |
| Claude API anahtarı | ✔ | yerel ses |
| Google hesabı (Antigravity CLI ile) | ✔ | yerel ses |

Sağlayıcıların kullanım ücretleri ve kotaları kendi hesabına yazılır.

## Gizlilik

Telemetri yok. API anahtarları Windows Kimlik Bilgileri Yöneticisi'nde, geçmiş ve ayarlar
`%LOCALAPPDATA%\Ultron` klasöründe durur. Sorduğun şeyler, gerektiğinde de ekran görüntüsü,
yalnızca bağladığın sağlayıcıya gider. Ücretsiz Gemini anahtarında Google bu verileri ürünlerini
geliştirmek için kullanabilir.

## Kaynaktan derleme

Gerekenler: Windows 11, Rust (stable, MSVC), Node 22+, Visual Studio C++ derleme araçları.

```powershell
npm install
npm run tauri build -- --no-bundle   # target\release\ultron.exe
cargo test --workspace
npm test
```

Yerel ses modeli depoda yok. Gömülmesi için
[seda-v0.2-tiny](https://huggingface.co/atasoglu/seda-v0.2-tiny) dosyalarını derlemeden önce
`build\models\speech\seda-tiny` klasörüne koy (`c16\`, `vad\` ve `tokens.txt`). Model olmadan da
derlenir, ama uyandırma sözü ve yerel ses çalışmaz.

Mimari ve geliştirme kuralları: [CLAUDE.md](CLAUDE.md) · Üçüncü taraf bileşenler: [THIRD-PARTY.md](THIRD-PARTY.md)
