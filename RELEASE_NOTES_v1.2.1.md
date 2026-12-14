# OrenjiNeko v1.2.1

Bản cập nhật bổ sung trò chuyện AI bằng mention thật trên Discord, tách xử lý mention khỏi trò chơi và làm rõ cách gửi ngữ cảnh tới nhà cung cấp AI.

**So sánh mã nguồn:** https://github.com/hakolilim/orenjineko/compare/v1.2.0...v1.2.1

## Nội dung nâng cấp so với v1.2.0

### Trò chuyện AI bằng mention

- Ngoài `/ai`, thành viên có thể mention trực tiếp bot trong kênh máy chủ: `@orenjineko <câu hỏi>`. Đây phải là mention Discord thật, không phải chuỗi tên bot được gõ như văn bản thường.
- Mention dùng chung luồng tạo câu trả lời với `/ai`: có streaming, ngữ cảnh kênh, hình ảnh và hiển thị công thức. Đây là mở rộng các khả năng AI đã có từ v1.2.0 sang mention, không phải một bộ AI mới. Mention luôn dùng chỉ dẫn hệ thống mặc định và phản hồi công khai trong kênh.
- Câu trả lời, các phần nối tiếp và ảnh công thức đều reply vào tin nhắn gốc, không ping lại người hỏi hoặc kích hoạt mention user/role/everyone trong nội dung do AI sinh ra. Lỗi đọc lịch sử hoặc gọi provider được phản hồi bằng thông báo thay vì để trạng thái loading mãi.
- Chỉ mention mà không có câu hỏi sẽ nhận hướng dẫn sử dụng, không gọi nhà cung cấp AI. Tin nhắn từ bot, webhook và DM không kích hoạt tính năng này.
- Muốn phản hồi riêng tư hoặc tuỳ chỉnh chỉ dẫn hệ thống, tiếp tục dùng `/ai message:<câu hỏi> visible:false` hoặc tuỳ chọn `system:<chỉ dẫn>` của `/ai`.

### Điều phối và giới hạn tải

- Mention AI có pool riêng gồm 4 worker, mỗi worker có hàng đợi tối đa 4 công việc đang chờ; không dùng hàng đợi xử lý trò chơi hoặc pool ACK của interaction.
- Tin nhắn mention được định tuyến sang AI và không được tính là lượt nối từ/đếm số. Khi tất cả hàng đợi mention đầy, công việc bị bỏ và ghi nhận chẩn đoán `ai_mention`; không bảo đảm có phản hồi khi quá tải.
- Không đổi danh sách slash command, schema dữ liệu hay luật chơi. `/help` được bổ sung hướng dẫn mention và giới hạn công khai/riêng tư.

### Tài liệu và quyền riêng tư

- README, Privacy Policy và Terms of Service giải thích cả `/ai` lẫn mention có thể gửi tối đa 10 tin nhắn trước đó và 4 ảnh từ lịch sử kênh tới provider, cùng câu hỏi hiện tại.
- `visible:false` chỉ giới hạn người nhìn thấy phản hồi trên Discord, **không** ngăn việc gửi câu hỏi và ngữ cảnh tới provider. Không dùng AI để gửi dữ liệu nhạy cảm hoặc nội dung không có quyền chia sẻ.
- Bổ sung kiểm thử hồi quy cho nhận diện mention, xử lý câu hỏi rỗng, tách hàng đợi và luồng phản hồi AI.

## Tương thích và cấu hình

- **Nâng từ v1.2.0 không cần migration Supabase.** `supabase/schema.sql`, `.env.example` và cấu hình không thay đổi; giữ nguyên `.env` hiện có.
- AI vẫn là tính năng tuỳ chọn, chỉ bật khi `AI_BASE_URL` hoặc `AI_API_KEY` có giá trị. Nếu `/ai` đang hoạt động, mention dùng cùng `AI_MODEL`, `AI_SYSTEM_PROMPT` và `AI_TIMEOUT_MS`, không cần biến môi trường mới. **Không có cờ bật/tắt riêng mention**: nâng cấp khi AI đã bật sẽ mở thêm cách gọi qua mention trong các kênh bot đọc được.
- Rà quyền đọc/gửi ở mọi kênh muốn dùng mention, không chỉ kênh trò chơi; thông báo cho thành viên về việc gửi ngữ cảnh tới provider. Pool mention có thể thêm tối đa 4 yêu cầu AI đồng thời ngoài `/ai`; cần dự trù quota/chi phí provider, không coi hàng đợi này là rate limit theo người dùng.
- Giới hạn ngữ cảnh được giữ nguyên từ v1.2.0: tối đa 10 tin nhắn **trước** tin hỏi và 4 URL ảnh mới nhất, không trùng, trong lịch sử đó. Ảnh đính kèm ngay trên tin mention hiện tại không được đưa vào request này.
- Bật **Message Content Intent** trong Discord Developer Portal. Bot cần View Channel, Send Messages, Embed Links; Read Message History cho ngữ cảnh và Attach Files cho ảnh công thức. Xem [README](README.md#chuẩn-bị-discord) để biết đầy đủ quyền dùng cho trò chơi.
- Gói `orenjineko-linux-x86_64.tar.gz` dành cho Linux x86_64; cần libcurl 4, OpenSSL 3, Cairo, font DejaVu Sans và chứng chỉ CA. Binary ở gốc gói, kèm tài liệu, `.env.example` và `supabase/schema.sql`; **không có `.env` thật hoặc khoá bí mật**.
- Các URL tải dưới đây chỉ hoạt động sau khi tag/release `v1.2.1` và hai asset đã được đăng trên GitHub.

## Cập nhật từ v1.2.0 với PM2

Dùng tài khoản đang quản lý PM2. Ví dụ dùng `$HOME/orenjineko`, tiến trình `orenjineko`, cổng `3000`; thay bằng giá trị triển khai thực tế nếu khác. **Tải, kiểm tra SHA-256 và giải nén thử trước khi dừng bot.** Không chạy bản cũ và bản mới đồng thời cho cùng shard.

```bash
(
  set -eu
  cd "$HOME/orenjineko"
  release_url=https://github.com/hakolilim/orenjineko/releases/download/v1.2.1
  download_dir=$(mktemp -d "$PWD/update-v1.2.1.XXXXXX")
  (
    cd "$download_dir"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz.sha256"
    sha256sum -c orenjineko-linux-x86_64.tar.gz.sha256
    mkdir unpacked
    tar -xzf orenjineko-linux-x86_64.tar.gz -C unpacked
    test -x unpacked/orenjineko
    test ! -e unpacked/.env
  )
  backup="$PWD/orenjineko.before-v1.2.1.$(date -u +%Y%m%dT%H%M%SZ)"
  cp -p orenjineko "$backup"
  printf 'Binary dự phòng (giữ đường dẫn này để rollback): %s\n' "$backup"
  pm2 stop orenjineko
  cp -a "$download_dir/unpacked/." "$PWD/"
  pm2 restart orenjineko
  pm2 logs orenjineko --lines 100 --nostream
)
```

`.env` không bị ghi đè và dữ liệu trò chơi vẫn nằm trong Supabase. Nếu thay binary hoặc restart thất bại, bot có thể đang dừng; thực hiện rollback bên dưới thay vì khởi chạy thêm instance mới.

### Nhiều shard

Tải, kiểm tra checksum và giải nén một lần như trên. Dừng **tất cả** tiến trình dùng chung binary trước khi chép gói; sau đó restart từng shard với tên PM2, `SHARD_ID`, `SHARD_COUNT` và cổng hiện có. Không đổi `SHARD_COUNT` trong lần cập nhật thông thường. Ví dụ khi đã có đúng ba tiến trình `orenjineko-0`, `orenjineko-1`, `orenjineko-2`, thay hai lệnh stop/restart trong đoạn trên bằng:

```bash
pm2 stop orenjineko-0 orenjineko-1 orenjineko-2
# Chép gói đã kiểm tra khi cả ba shard đều đã dừng.
pm2 restart orenjineko-0 orenjineko-1 orenjineko-2
```

Đây là restart các tiến trình đã tồn tại, không phải lệnh tạo shard mới. Kiểm tra API/log của từng shard trên cổng tương ứng (`3000 + SHARD_ID` nếu `PORT` để trống).

## Deploy mới trên Debian 12 x86_64

Cần Node.js LTS và [PM2](https://pm2.keymetrics.io/docs/usage/quick-start/) đã cài; xác nhận `pm2 --version` trước khi tiếp tục. Các lệnh dưới đây cài thư viện hệ thống và tải bản phát hành cố định v1.2.1, **không dùng để thay binary của bot đang chạy**:

```bash
sudo apt update
sudo apt install -y libcurl4 libssl3 libcairo2 fonts-dejavu-core ca-certificates curl

(
  set -eu
  install -d -m 700 "$HOME/orenjineko"
  cd "$HOME/orenjineko"
  release_url=https://github.com/hakolilim/orenjineko/releases/download/v1.2.1
  download_dir=$(mktemp -d "$PWD/install-v1.2.1.XXXXXX")
  (
    cd "$download_dir"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz"
    curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz.sha256"
    sha256sum -c orenjineko-linux-x86_64.tar.gz.sha256
  )
  tar -xzf "$download_dir/orenjineko-linux-x86_64.tar.gz" -C "$PWD"
  test -f .env || install -m 600 .env.example .env
  chmod 600 .env
)
```

1. Điền `BOT_TOKEN`, `SUPABASE_URL`, `SUPABASE_KEY` vào `$HOME/orenjineko/.env`; xem [các biến môi trường](README.md#biến-môi-trường) nếu bật AI hoặc sharding. Không chia sẻ file này.
2. Với project Supabase mới, chạy `supabase/schema.sql` trong SQL Editor. Database đang chạy v1.2.0 không cần chạy lại schema. Nếu chuyển từ bản cũ hơn, kiểm tra ghi chú migration và hàm `increment_stat` trong README/schema trước khi chạy.
3. Mời bot với các scope `bot`, `applications.commands`, bật Message Content Intent và cấp quyền như mục tương thích.
4. Khởi động bằng đúng tài khoản PM2 sẽ dùng để vận hành:

```bash
cd "$HOME/orenjineko"
pm2 start "$PWD/orenjineko" --name orenjineko \
  --interpreter none --cwd "$PWD" --kill-timeout 60000
pm2 logs orenjineko --lines 100 --nostream
```

Sau khi kiểm tra ổn định, chạy `pm2 save`. Để tự khởi động cùng VPS, chạy `pm2 startup`, thực hiện lệnh PM2 in ra, rồi `pm2 save` lại.

## Kiểm tra sau deploy

```bash
curl -fsS http://127.0.0.1:3000/api/status
pm2 status
pm2 logs orenjineko --lines 100 --nostream
```

- Đợi API trả `"ready": true`; kiểm tra log READY/RESUMED và trường `gateway`. `/health` chỉ xác nhận web server hoạt động, không chứng minh Discord đã sẵn sàng.
- Thử `/ping`, autocomplete, một lượt nối từ/đếm số và nút duyệt từ nếu có cấu hình.
- Nếu bật AI: thử `/ai` công khai và `visible:false`; mention bot kèm câu hỏi trong kênh test; mention không có câu hỏi phải trả hướng dẫn. Kiểm tra streaming, ngữ cảnh, ảnh/công thức nếu provider hỗ trợ. Không dùng dữ liệu nhạy cảm trong thử nghiệm.
- Xác nhận mention không tạo lượt chơi trong kênh trò chơi; bot/webhook/DM không kích hoạt mention AI. Theo dõi log `ai_mention` nếu bị quá tải.
- Với nhiều shard, kiểm tra từng tiến trình/cổng, không chỉ shard 0. Chạy `pm2 save` sau khi xác nhận trạng thái ổn định.

## Rollback về v1.2.0

Không cần rollback database khi quay từ v1.2.1 về v1.2.0 vì schema không đổi. Dùng **đường dẫn binary dự phòng đã in khi cập nhật**, không xoá `.env` hoặc dữ liệu Supabase:

```bash
# Thay đường dẫn ví dụ bên dưới bằng file backup thực tế.
backup="$HOME/orenjineko/orenjineko.before-v1.2.1.<timestamp>"
test -f "$backup" && (
  set -eu
  pm2 stop orenjineko
  cp -p "$backup" "$HOME/orenjineko/orenjineko"
  pm2 restart orenjineko
  pm2 logs orenjineko --lines 100 --nostream
)
```

Kiểm tra lại `/api/status`, trò chơi và `/ai`. Với nhiều shard, dừng tất cả shard trước khi khôi phục binary dùng chung, rồi restart từng shard với cấu hình cũ. Sau rollback, AI bằng mention không còn khả dụng; `/ai` vẫn hoạt động theo v1.2.0.

## Tự build từ mã nguồn

Yêu cầu Rust/Cargo 1.88+ và các thư viện hệ thống trong README. Dùng bản sao mã nguồn riêng, không dùng thư mục đang chứa binary triển khai. Các lệnh sau yêu cầu tag `v1.2.1` đã được đẩy lên remote:

```bash
git clone https://github.com/hakolilim/orenjineko.git orenjineko-src
cd orenjineko-src
git fetch origin --tags
git switch --detach v1.2.1
cargo build --release --locked --offline
```

Binary nằm ở `target/release/orenjineko`. Tải/build xong mới dừng bot, sao lưu binary cũ, thay binary triển khai và khởi động lại như hướng dẫn PM2. Giữ nguyên `.env`; không chạy hai instance của cùng shard để thử cập nhật.

## Xác minh bản phát hành

- `cargo fmt --check` và `cargo clippy --locked --offline --all-targets -- -D warnings`: đạt.
- `cargo test --locked --offline`: **99 bài kiểm thử đạt, 0 thất bại** (v1.2.0 có 92 bài).
- `cargo build --release --locked --offline`: thành công với Rust/Cargo 1.100.0 trên Ubuntu 24.04 x86_64. Gói dùng liên kết động tới các thư viện hệ thống nêu trong README.
- Chưa kiểm thử runtime trực tiếp trên Debian 12, deploy lên VPS hoặc gọi Discord/Supabase/provider AI thật trong quá trình chuẩn bị release. Cần thực hiện checklist sau deploy trên môi trường của bạn; build/test local không thay thế bước này.
