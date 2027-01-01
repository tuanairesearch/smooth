# Smooth, bản custom

Đây là bản **đã sửa** từ [Smooth của fursonek và cộng đồng](https://github.com/fursonek/smooth), dựa trên bản 0.7.1, sửa từ tháng 12/2026 đến tháng 1/2027.
Đây không phải bản gốc. Có lỗi ở bản này thì đừng báo cho tác giả gốc.

Ý tưởng và phần dùng thử là của [tuanairesearch](https://github.com/tuanairesearch), code của phần sửa do AI (Claude) viết.

## Smooth là gì

Một chương trình thay cho taskbar, Start và Alt+Tab của Windows 11. Bản này thêm một "dynamic island" nằm trên đỉnh màn hình, cho người vừa làm việc vừa nghe nhạc.

## Khác gì bản gốc

**Island**

- Nằm trên đỉnh màn hình được, bấm vào thì mở xuống dưới.
- Hiện hai việc cùng lúc, như nhạc và đồng hồ focus. Âm lượng, Caps Lock, "Copied" chỉ mượn chỗ ở giữa một chút.
- Lời bài hát dài thì tự xuống dòng, island phình theo. Có nút lặp bài.
- Ảnh chụp màn hình và file kéo thả nằm đợi ở đó, tới khi bạn kéo đi hoặc xóa.
- Tin nhắn Zalo hiện trên island thay cho cửa sổ ở góc, số tin hiện trên icon Zalo. Smooth đọc từ chính cửa sổ đó, ngay trên máy bạn, không gửi đi đâu.
  Mặc định là bật. Muốn chỉ hiện tên hoặc tắt thì vào **Settings → Notifications → Zalo**.

**Start**

- All apps nằm ở trang riêng, trang chính chỉ còn app ghim và file gần đây.
- Kéo mép để cao thấp tùy ý. App ghim cuộn riêng, file gần đây luôn nằm dưới.
- Kéo app đè lên app khác thì cả hai thu nhỏ vào một thư mục, bấm vào là đặt tên.
- Cuộn nhanh không mất icon.

**Còn lại**

- Lịch cuộn dọc như của Windows, xem tháng khác không làm đổi ngày đang chọn.
- Bảng đang mở tự đóng khi đưa chuột ra xa, và có thể ghim lại.
- Có thể để một đồng hồ nhỏ ở góc màn hình khi taskbar ẩn.

## Dùng thử

Cần Windows 11. Tải `smooth.exe` ở [trang phát hành](https://github.com/tuanairesearch/smooth/releases/latest), máy dùng chip ARM thì tải `smooth-arm64.exe`. Mở PowerShell trong thư mục có `smooth.exe`:

```
.\smooth.exe --try        chạy cạnh taskbar gốc, không đụng gì tới máy
.\smooth.exe --install    cài thật, thay taskbar
.\smooth.exe --quit       tắt
.\smooth.exe --restore    trả lại taskbar gốc nếu có trục trặc
.\smooth.exe --uninstall  gỡ hẳn
```

File không có chữ ký số nên Windows có thể cảnh báo ở lần mở đầu.

Số phiên bản có bốn phần: ba số đầu là bản gốc mà bản này dựa vào, số cuối là thứ tự bản ở đây, tính từ 0. Ví dụ 0.7.1.0 là bản đầu tiên dựa trên 0.7.1.
Khi có bản mới, Smooth tự báo trên island, và chỉ cài khi bạn bấm.

Muốn tự build thì cài [Rust](https://rustup.rs) và Visual Studio C++ Build Tools, rồi chạy `cargo build --release`. File nằm trong `target\release`.

## Bật island

Lần đầu mở thì island vẫn nằm dưới taskbar. Vào **Settings → Islands**, mục **Pill**:

1. Bật **At the top of the screen**.
2. Tắt **Point at the music to open the player** nếu muốn bấm mới mở.
3. Bật **Lyrics** nếu muốn có lời. Khi bật, tên bài và tên ca sĩ được gửi tới lrclib.net để tìm lời.

## Giấy phép

GPL-3.0, như bản gốc. Bạn được dùng, sửa và chia sẻ lại, miễn là giữ giấy phép này và kèm mã nguồn. Smooth là dự án độc lập, không liên quan tới Microsoft.
