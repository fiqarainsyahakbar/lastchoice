# Last Choice

![Rust](https://img.shields.io/badge/Rust-2021_Edition-000000?style=flat-square&logo=rust)
![Platform](https://img.shields.io/badge/Platform-Windows_10%2F11-0078D6?style=flat-square&logo=windows)
![API](https://img.shields.io/badge/Win32_API-Native_GDI_%26_DWM-1E293B?style=flat-square)

**Last Choice** adalah aplikasi *overlay* desktop ringan yang dibangun sepenuhnya menggunakan **Rust** dan **Native Win32 API** tanpa dependensi *web framework* atau *heavy GUI library*. Aplikasi ini dirancang untuk membantu pemain dalam game berbasis susun/sambung kata di Roblox secara *real-time* melalui pembacaan kartu huruf langsung dari layar.

---

## Fitur Utama

* **Pemindai Kartu Huruf Real-Time (`Bidik Huruf Overlay`)**
  * Jendela bidik transparan (`LWA_COLORKEY`) yang dapat digeser (*drag*) dan diubah ukurannya (*resize*) dari segala sisi untuk diarahkan tepat ke area munculnya kartu huruf di layar.
  * Pemindaian cepat menggunakan `BitBlt` dan `GetDIBits` dengan *hashing* piksel sehingga pemrosesan hanya berjalan ketika huruf di layar berubah.
* **Ekstraksi Siluet & Template Matching 32×32**
  * Memisahkan kartu putih bersudut melengkung (*rounded corners*), *outline* hitam huruf, dan lubang internal huruf (`O`, `D`, `B`, `A`, `P`, `R`, `Q`) menggunakan algoritma *multi-stage flood-fill* dan analisis topologi lubang.
  * Mencocokkan siluet piksel 32×32 terhadap multi-font membulat (`Fredoka`, `Arial Rounded MT Bold`, `Segoe UI Black`, `Arial Black`, dll.) menggunakan **Bidirectional Chamfer Distance**.
* **Self-Learning Pattern Cache (`learned_glyphs.bin`)**
  * Jika terjadi salah baca pada huruf tertentu dan pengguna mengoreksinya secara manual lewat *keyboard*, aplikasi otomatis menyimpan pola 32×32 kartu tersebut ke dalam file `learned_glyphs.bin` agar pembacaan berikutnya akurat 100%.
* **Mesin Kamus & Prioritas Kata Jebakan (*Trap-Word Ranking*)**
  * Mengindeks ribuan kosakata dari `src/words.txt` berdasarkan huruf awal saat kompilasi (`include_str!`).
  * Otomatis memprioritaskan kata dengan akhiran `-ses` serta huruf akhir yang sulit dibalas lawan (`X`, `Z`, `Q`, `Y`, `V`, `K`, `J`).
  * Mendukung filter akhiran manual menggunakan notasi titik (contoh: mengetik `ab.x` akan mencari kata berawalan `AB` dan berakhiran `X`).
* **Pelacak Sesi Anti-Duplikat**
  * Setiap kata yang sudah digunakan dalam satu ronde otomatis ditandai hangus agar tidak muncul kembali hingga sesi di-reset.
* **Humanized Auto-Typer**
  * Berpindah fokus secara otomatis ke jendela Roblox (`Alt + Tab`), mengetikkan sisa huruf yang belum tertulis dengan jeda ketik dinamis (memperhitungkan pergantian tangan kiri/kanan dan huruf ganda), lalu menekan `Enter`.

---

## Cara Kerja Mesin Pemindai

1. **Screen Capture:** Mengambil area piksel di dalam jendela `✥ BIDIK HURUF ROBLOX` setiap ~30 ms.
2. **Tile Segmentation:** Mendeteksi komponen putih ber rasio persegi (kartu huruf) dan membuang area latar luar (*rounded corners*) menggunakan *flood-fill* dari tepi *bounding box*.
3. **Hole Topology Analysis:** Menghitung jumlah pulau tertutup di dalam siluet huruf untuk membedakan kelompok huruf berlubang (`0`, `1`, atau `2` lubang).
4. **32×32 Normalization & Chamfer Scoring:** Melakukan *resampling* siluet ke matriks `32×32`, menghitung jarak *blur map* dua arah terhadap template bawaan maupun template hasil *auto-learn*, lalu memilih skor tertinggi.

---

## Kontrol & Pintasan Keyboard

| Input / Tombol | Fungsi |
| :--- | :--- |
| **`F2` (Global Hotkey)** | Mengaktifkan atau menonaktifkan pemindaian otomatis (`AUTO: ON / OFF`) |
| **Klik Kartu / Tombol `1`–`0`** | Memilih kata pada urutan ke-1 hingga ke-10 dan langsung mengetikkannya ke Roblox |
| **`Enter`** | Memilih dan mengetikkan kata teratas pada daftar saat ini |
| **`Scroll Wheel`** | Menggulir (*scroll*) daftar rekomendasi kata |
| **`A`–`Z` / `.` (Titik)** | Menambah filter *hint* manual atau menentukan huruf akhir (misal: `st.z`) |
| **`Backspace`** | Menghapus karakter *hint* terakhir (sekaligus memicu *auto-learn* jika dikoreksi) |
| **`Spasi`** | Me-reset sesi permainan (menghapus daftar kata yang sudah terpakai) |
| **`Esc` / Tombol `×`** | Menutup aplikasi |

---

## Struktur Proyek

```text
last-choice/
├── Cargo.toml          # Konfigurasi proyek & dependensi Win32 API
├── README.md           # Dokumentasi proyek
└── src/
    ├── main.rs         # Seluruh logika UI Win32, scanner CV, dictionary engine, & auto-typer
    └── words.txt       # Daftar kosakata bahasa Inggris (satu kata per baris)
