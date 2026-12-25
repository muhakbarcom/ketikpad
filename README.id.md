# SlashPad untuk Windows

[English](README.md) · **Bahasa Indonesia**

Notepad gratis dan open-source untuk Windows dengan gaya ngetik seperti Notion: perintah slash, shortcut Markdown, dan blok yang bisa digeser. Satu file `.exe` portable sekitar **700 KB**, tanpa installer, tanpa akun, tanpa Electron. Dibangun native dengan Rust dan Direct2D.

**[Unduh untuk Windows](https://github.com/muhakbarcom/slash-pad/releases/latest/download/slash-pad.exe)** · [Situs web](https://muhakbarcom.github.io/slash-pad/id/)

![SlashPad dengan tab, breadcrumb, halaman bertingkat, dan halaman berisi to-do](docs/pages-light.png)

## Fitur

- **Menu slash**: ketik `/` lalu pilih blok, atau terus ketik untuk menyaring (`/todo`, `/h2`, `/kode`).
- **Markdown sambil ngetik**: `#`, `-`, `1.`, `[]`, `>` dan lainnya langsung jadi blok; `**tebal**`, `*miring*`, `~~coret~~`, dan `` `kode` `` langsung berubah gaya begitu ditutup.
- **Blok**: teks, tiga tingkat judul, daftar bullet, nomor, dan to-do, toggle, kutipan, callout, kode, dan garis pemisah. Semuanya bisa bertingkat.
- **Tabel**: ketik `/tabel` lalu pindah antar sel dengan `Tab` dan `Enter`. Tambah baris dan kolom lewat tepinya, atur perataannya dari menu, atau tempel sel langsung dari spreadsheet.
- **Gambar**: ketik `/gambar`, tempel screenshot, atau jatuhkan file ke halaman, lalu tarik tepinya untuk mengubah ukuran. Gambar disalin ke folder `images` di sebelah halamanmu.
- **Catat cepat**: `Ctrl + J` membuka halaman hari ini, dan `Ctrl + M` membukanya di jendela kecil yang selalu di atas. Pilih pintasan lewat ikon catatan supaya bisa dibuka dari aplikasi mana pun; SlashPad lalu tetap berjalan di dekat jam, dan bisa ikut menyala bersama Windows kalau kamu mau.
- **Geser untuk menyusun**: arahkan mouse ke baris lalu tarik titik-titiknya, atau klik untuk menduplikasi, menghapus, atau mengubah jenisnya.
- **Tab**: buka beberapa halaman sekaligus dan geser urutannya; tiap tab mengingat posisi dan riwayat undo-nya saat kamu berpindah-pindah.
- **Halaman di dalam halaman**: bisa bertingkat sedalam apa pun; breadcrumb menunjukkan posisimu dan jalan kembali ke atas. Ketik `/page` untuk menambah subhalaman beserta tautannya, atau seret halaman di sidebar untuk menyusunnya.
- **Halaman dengan pencarian instan**: `Ctrl + K` mencari di judul dan isi.
- **Cari dan ganti**: `Ctrl + F` menandai semua yang cocok di halaman, termasuk di dalam toggle yang tertutup; `Ctrl + H` mengganti satu atau semuanya tanpa menghilangkan format.
- **Tautan berjudul**: pilih beberapa kata lalu tekan `Ctrl + K`, tempel alamat di atasnya, atau ketik `[teks](https://…)`.
- **Tempat sampah**: halaman yang dihapus tetap ada di sana sampai kamu memulihkannya beserta subhalamannya, atau menghapusnya selamanya.
- **Terang dan gelap**: mengikuti Windows sampai kamu memilih sendiri.
- **Update sekali klik**: aplikasi memberi tahu kalau ada versi baru, menampilkan perubahannya, lalu memasangnya.
- **File tetap milikmu**: tiap halaman adalah file `.md` biasa, tersimpan otomatis, dan tidak pernah keluar dari PC kamu. Aplikasi hanya online untuk mencari update.

| Menu slash | Blok dengan tema gelap |
| --- | --- |
| ![Menu slash](docs/slash.png) | ![Blok dengan tema gelap](docs/blocks-dark.png) |

![Halaman dengan gambar dan tabel](docs/table-light.png)

## Instalasi

1. Unduh [`slash-pad.exe`](https://github.com/muhakbarcom/slash-pad/releases/latest/download/slash-pad.exe) lalu jalankan. File belum memiliki sertifikat code-signing, jadi Windows SmartScreen mungkin muncul: pilih **More info** → **Run anyway**.
2. Halaman disimpan di `Documents\SlashPad`. Kalau ingin catatan ikut bersama aplikasinya, buat folder bernama `data` di sebelah `slash-pad.exe` sebelum menjalankannya.
3. Mulai versi 0.2.0, aplikasi bisa memperbarui dirinya sendiri lewat tombol di bagian bawah sidebar. Aplikasi mengecek versi baru ke GitHub sekali sehari, dan ini bisa dimatikan di sana. Lihat [changelog](CHANGELOG.md).

## Shortcut ngetik

| Ketik di awal baris | Hasil |
| --- | --- |
| `#` `##` `###` + spasi | Judul 1, 2, 3 |
| `-` atau `*` + spasi | Daftar bullet |
| `1.` + spasi | Daftar nomor |
| `[]` + spasi | To-do |
| `>` + spasi | Toggle |
| `"` + spasi | Kutipan |
| `!` + spasi | Callout |
| ` ``` ` | Blok kode |
| `---` | Garis pemisah |

## Shortcut keyboard

| Pintasan | Aksi |
| --- | --- |
| `Ctrl + K` | Cari halaman, atau beri tautan pada teks yang dipilih |
| `Ctrl + F` / `H` | Cari / ganti di halaman |
| `F3` / `Shift + F3` | Hasil berikutnya / sebelumnya |
| `Ctrl + N` | Halaman baru |
| `Ctrl + T` / `W` | Tab baru / tutup tab |
| `Ctrl + Tab`, `Ctrl + 1` … `9` | Pindah tab |
| `Alt + ←` / `→`, atau tombol samping mouse | Mundur / maju |
| `Ctrl + klik` atau klik tengah pada halaman | Buka di tab baru |
| `Ctrl + B` / `I` / `U` / `E` | Tebal / miring / garis bawah / kode |
| `Ctrl + Shift + S` | Coret |
| `Ctrl + Shift + 0` … `8` | Ubah jadi teks, judul 1–3, to-do, bullet, nomor, toggle, kode |
| `Ctrl + J` | Halaman hari ini |
| `Ctrl + M` | Jendela kecil berisi halaman hari ini, dan sebaliknya; `Esc` menutupnya |
| `Tab` / `Shift + Tab` | Masuk / keluar satu tingkat, atau ke sel tabel berikutnya / sebelumnya |
| `Shift + Enter` | Ganti baris di dalam blok atau sel |
| `Ctrl + Enter` | Centang to-do, buka toggle, atau keluar dari blok kode atau tabel |
| `Ctrl + Shift + ↑` / `↓` | Pindahkan blok |
| `Ctrl + D` | Duplikat blok |
| `Ctrl + Shift + V` | Tempel sebagai teks polos |
| `Ctrl + klik` | Buka tautan |
| `Ctrl + Shift + L` | Terang / gelap |
| `Ctrl + \` | Tampilkan / sembunyikan sidebar |

## Build dari source

Membutuhkan [Rust](https://rustup.rs) dengan toolchain Windows MSVC.

```powershell
cargo test
cargo build --release
```

Hasilnya ada di `target/release/slash-pad.exe`.

## Lisensi

[MIT](LICENSE). SlashPad adalah proyek independen dan tidak berafiliasi dengan Notion Labs, Inc.
