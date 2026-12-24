# Mission dan GitHub Pull Request

Catatan desain untuk integrasi GitHub Sakti.

## Satu Mission, satu PR sebagai default

Mission adalah unit pekerjaan yang disetujui user. Diskusi, spesifikasi, Work Slice, Worker, dan Verify tetap berada di Mission. Untuk project yang terhubung ke GitHub, PR adalah tempat tim melihat diff, memberi review, dan memantau CI.

- **Specify** bisa membuka Draft PR begitu ada perubahan spesifikasi yang memang akan disimpan di repo. Kalau spesifikasi tersimpan di Sakti, buka Draft PR saat commit implementasi pertama siap.
- **Build** mengumpulkan hasil Worker ke branch Mission. Leader memperbarui PR yang sama sepanjang pekerjaan.
- **Verify** memeriksa hasil gabungan. Leader menangani temuan Verify dan feedback dari PR sebelum menandai PR siap direview.
- **Merge** mengikuti aturan repo. Mission menjadi **Done** ketika GitHub mengonfirmasi semua PR yang diperlukan telah merge.

**Approve & Start Build** mengizinkan eksekusi Mission. Cara menerima hasilnya ke branch utama mengikuti konfigurasi project dan aturan repo.

## Base Mission dan integrasi ke branch utama

Pin base yang dipakai untuk review dan Build. Kalau branch utama maju, Mission tetap bisa disubmit, diapprove, dan dikerjakan dengan base yang dipin.

Sebelum merge, verifikasi hasil integrasi dengan tip branch tujuan terbaru. Jika project memakai merge queue, serahkan pengurutan merge ke sana. Jika base berubah selama proses, hasil integrasi terbaru perlu diverifikasi lagi. Kalau terjadi konflik atau CI gagal, kirim detailnya ke Leader agar bisa memperbaiki PR yang sama. Libatkan user jika perbaikan membutuhkan keputusan yang mengubah scope atau spesifikasi yang sudah disetujui.

## Kapan satu Mission menghasilkan beberapa PR

Kalau semua perubahan perlu direview dan masuk bersama, gunakan beberapa Work Slice dalam satu PR. Contohnya skema audit event, API, dan UI yang hanya bisa dirilis sebagai satu kesatuan.

PR terpisah masuk akal jika perubahan pertama tetap aman dan berguna untuk di-merge walaupun tahap berikutnya tertunda atau batal. Contohnya shared builder untuk Captain bisa masuk dulu jika Verify dan managed Build masih bekerja lewat jalur masing-masing. Jika migrasi Verify membutuhkan builder tersebut sebelum PR Captain merge, gunakan stacked PR dalam Mission yang sama.

1. Leader menerbitkan PR A ke branch utama.
2. Worker B mulai dari branch PR A. PR B menargetkan branch A, sehingga reviewer melihat diff milik B.
3. Setelah A merge, Sakti memindahkan PR B ke branch utama dengan membawa perubahan B saja, termasuk jika A di-squash. Jalankan ulang pemeriksaan pada hasilnya.
4. Jika langkah itu konflik, Leader menerima detail konflik dan memperbaiki PR B.

Stack adalah pilihan Leader untuk pekerjaan yang punya urutan merge. Approval tetap berlaku untuk Mission, dan status Done menunggu semua PR yang diperlukan.

## Issue yang terkait

Simpan relasi issue pada Mission. Saat Mission dibuat dari GitHub Issue atau user menautkan issue yang sudah ada, tambahkan referensinya secara otomatis ke PR yang relevan, termasuk setiap PR dalam stack. Contoh referensi di deskripsi PR adalah `Refs #123`.

PR perantara membawa referensi saja. Penutupan issue mengikuti seluruh pekerjaan yang dilacak oleh issue tersebut. Kalau Mission mencakup seluruh issue, tunggu sampai semua PR yang diperlukan sudah merge. Jika Mission hanya mengerjakan sebagian issue, pertahankan relasinya dan biarkan issue terbuka.

## Referensi implementasi lokal

Autopr memungkinkan satu parent thread menerbitkan PR untuk subagent, lalu memulai subagent lain dari branch yang sudah dipublikasikan lewat `stackOn`. Aku belum menemukan proses otomatis untuk memindahkan target PR berikutnya sesudah PR awal merge atau untuk menautkan issue ke PR. [Tool subagent](/tmp/autopr/packages/agent/src/subagents.ts:109) · [Pemilihan base branch](/tmp/autopr/packages/backend/convex/subagents.ts:154) · [Pembuatan PR](/tmp/autopr/apps/web/src/lib/thread-git-workflow-server.ts:384)
