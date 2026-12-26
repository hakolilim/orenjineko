# OrenjiNeko

Bot Discord tiếng Việt với trò chơi nối từ, đếm số và trò chuyện cùng AI. Dữ liệu trò chơi được lưu trên **Supabase (Postgres)**, có cache RAM để xử lý lượt chơi nhanh và khôi phục trạng thái khi khởi động lại. Cache được đồng bộ lại từ Supabase định kỳ (mặc định 10 phút) nên luôn phản ánh dữ liệu trong database.

[Mã nguồn](https://github.com/hakolilim/orenjineko) · [Support Discord Server](https://discord.gg/NC7Ks2c5wE) · [Privacy Policy](PRIVACY_POLICY.md) · [Terms of Service](TERMS_OF_SERVICE.md)

Người duy trì: **hakolilim**. Để được hỗ trợ, báo lỗi hoặc yêu cầu truy cập, sửa, xoá dữ liệu, hãy liên hệ trực tiếp người duy trì tại server hỗ trợ.

## Tính năng

- Nối từ tiếng Việt giữa các thành viên hoặc chơi với bot; hỗ trợ nhiều kênh trong cùng máy chủ.
- Đếm số luân phiên giữa các thành viên, lưu số hiện tại và người đếm gần nhất.
- Bảng xếp hạng nối từ theo máy chủ, thống kê cá nhân và thống kê toàn bot.
- Báo cáo từ không phù hợp, đề xuất từ mới và quản lý danh sách đen qua kênh duyệt.
- Chat AI bằng `/ai` hoặc mention thật `@orenjineko <câu hỏi>` trong kênh máy chủ, qua API tương thích OpenAI Chat Completions, có streaming và hỗ trợ ngữ cảnh hình ảnh.
- Trang trạng thái, gợi ý nối từ, API trạng thái và hai trang chính sách công khai.

## Cập nhật lên v1.2.2

Xem [release note v1.2.2](RELEASE_NOTES_v1.2.2.md) để biết bản sửa ngữ cảnh hội thoại AI, hướng dẫn cập nhật PM2 (một hoặc nhiều shard), kiểm tra sau triển khai và rollback về v1.2.1. Khi nâng từ v1.2.1, không cần đổi schema Supabase hoặc biến môi trường; giữ nguyên `.env` hiện có.

## Cài đặt và chạy

### Yêu cầu

- Linux với libcurl 4, OpenSSL 3, Cairo, font DejaVu Sans và bộ chứng chỉ CA. Cần **Rust và Cargo 1.88+** khi tự build từ mã nguồn.
- Một ứng dụng bot Discord và bot token.
- Một project Supabase với URL và khoá `service_role`.
- Kết nối tới Discord, Supabase và GitHub khi khởi tạo từ điển lần đầu; thêm kết nối tới nhà cung cấp AI nếu bật AI qua `/ai` hoặc mention.

### Chuẩn bị Discord

Tạo ứng dụng bot của riêng bạn trong [Discord Developer Portal](https://discord.com/developers/applications), lấy bot token và bật **Message Content Intent**. Mã nguồn sử dụng các intent `Guilds`, `GuildMessages` và `MessageContent`.

Mời bot vào máy chủ với các scope `bot` và `applications.commands`. Cấp quyền **View Channel**, **Send Messages**, **Embed Links** và **Add Reactions**. Dùng thêm **Read Message History** cho đếm số và ngữ cảnh AI, cùng **Attach Files** cho ảnh công thức trong câu trả lời AI. Bot cần truy cập được kênh trò chơi và kênh báo cáo nếu sử dụng tính năng duyệt từ.

### Deploy từ GitHub Release

Gói [Linux x86_64](https://github.com/hakolilim/orenjineko/releases/latest) chạy trên Debian 12 x86_64. Binary `orenjineko` nằm ngay ở gốc gói nén, cùng với `.env.example` và `supabase/schema.sql`. Giải nén trong `$HOME/orenjineko` để binary nằm ở `$HOME/orenjineko/orenjineko`.

Trên VPS Debian 12, cài thư viện, tải gói và file `.sha256` vào cùng một thư mục bằng tài khoản quản lý PM2. Kiểm tra SHA-256 của gói `.tar.gz` trước khi giải nén.

```bash
sudo apt update
sudo apt install -y libcurl4 libssl3 libcairo2 fonts-dejavu-core ca-certificates curl

install -d -m 700 "$HOME/orenjineko"
cd "$HOME/orenjineko"
release_url=https://github.com/hakolilim/orenjineko/releases/latest/download
curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz" &&
  curl -fLO "$release_url/orenjineko-linux-x86_64.tar.gz.sha256" &&
  sha256sum -c orenjineko-linux-x86_64.tar.gz.sha256 &&
  tar -xzf orenjineko-linux-x86_64.tar.gz
```

Tạo cấu hình riêng trên VPS hoặc dùng `.env` hiện có.

```bash
test -f .env || install -m 600 .env.example .env
chmod 600 .env
```

Điền `BOT_TOKEN`, `SUPABASE_URL` và `SUPABASE_KEY` theo mục [Biến môi trường](#biến-môi-trường). Với project Supabase mới, chạy `supabase/schema.sql` trong SQL Editor. Với database đã có từ trước, chạy khối hàm `increment_stat` ở cuối `supabase/schema.sql` **trước khi** khởi động bản release này (bot dùng hàm đó để cộng dồn bộ đếm `global_stats`). Dừng instance bot cũ trước khi khởi động bản release dùng cùng database.

Khởi động lần đầu bằng PM2. Thư mục làm việc trỏ đến nơi chứa `.env`.

```bash
pm2 start "$PWD/orenjineko" --name orenjineko \
  --interpreter none --cwd "$PWD" --kill-timeout 60000
pm2 logs orenjineko --lines 50 --nostream
curl -fsS http://127.0.0.1:3000/api/status
```

Dùng cổng `PORT` trong `.env` nếu đã đổi cổng mặc định. Khi API trả `"ready": true`, chạy `pm2 save`. Nếu PM2 chưa tự chạy khi VPS khởi động, dùng `pm2 startup`, chạy lệnh PM2 in ra rồi chạy `pm2 save`. [Hướng dẫn PM2 Startup](https://pm2.keymetrics.io/docs/usage/startup/)

Để cập nhật bản đã chạy bằng PM2, làm theo [hướng dẫn nâng lên v1.2.2](RELEASE_NOTES_v1.2.2.md#cập-nhật-từ-v121-với-pm2): tải và kiểm tra checksum trước khi dừng bot, sao lưu bản hiện tại rồi mới thay binary. File `.env` không có trong gói phát hành và được giữ nguyên qua các lần cập nhật.

#### Chẩn đoán khi Discord liên tục reconnect

Trước khi restart, lưu trạng thái PM2 và đoạn log **từ trước lần rớt đầu tiên**, không chỉ các dòng báo rate limit. Với nhiều shard, thu log của từng shard trong cùng khoảng thời gian; xác minh mỗi `SHARD_ID` chỉ có một tiến trình và tất cả dùng cùng `SHARD_COUNT`. Giữ hoặc xoay vòng log sao cho còn dữ liệu ít nhất qua một chu kỳ lỗi (ví dụ 7 ngày trở lên nếu lỗi xuất hiện sau một tuần).

```bash
pm2 status
pm2 describe orenjineko
pm2 logs orenjineko --lines 300 --nostream
curl -fsS http://127.0.0.1:3000/api/status
```

Dùng tên PM2/cổng của từng shard nếu khác mặc định. Đối chiếu PID, số lần restart và thời điểm trong log PM2 với `at_ms` (Unix mili giây), `shard` và `attempt` của bot. Có thể lưu định kỳ `/api/status` để theo dõi lịch sử; trường `gateway` chỉ giữ bộ đếm theo vòng đời tiến trình và mẫu cuối, không phải lịch sử đầy đủ. `/health` chỉ xác nhận web server còn trả lời.

- `reason=gateway_reconnect detail="op=7"`: Discord chủ động yêu cầu kết nối lại. Nếu sau đó có `resumed`, bot đã phục hồi phiên thành công; đây không phải lỗi cần loại bỏ. Đứt mạng/WebSocket cũng có thể được phục hồi bằng RESUME, nhưng không thể bảo đảm ngăn mọi lần ngắt kết nối từ Discord hoặc mạng VPS.
- `reason=heartbeat_timeout`: bot chưa **xử lý** được ACK trước hạn. So `last_rtt_ms`, `last_ack_at_ms` và `loop_late_ms`; timeout một mình không phân biệt được mất gói, ACK chậm hay luồng Gateway xử lý trễ. Khi `loop_late_ms` lớn, đối chiếu tải CPU/RAM và log hệ thống của VPS. RTT là mẫu của ACK gần nhất đã nhận, không phải RTT của heartbeat bị mất.
- `reason=transport_connect` hoặc `reason=websocket_upgrade`: lỗi trước khi Gateway sẵn sàng; HTTP 429 tại Upgrade khác với REST 429. `reason=websocket_receive` là lỗi khi đọc WebSocket đang mở.
- `close_code=Some(4008)` là rate limit trên Gateway; `4007`/`4009` hoặc `op=9 resumable=false` dẫn đến IDENTIFY mới. So `mode=identify` với `mode=resume`, cùng `retry_ms` và `backoff_reset`, trước khi kết luận về giới hạn IDENTIFY.
- `Discord REST 429` ghi nhóm endpoint đã ẩn ID/token, `global`, `retry_after_s` và lần thử; dòng này không tự giải thích một lần rớt Gateway.
- `Discord REST transport` ghi `curl_code`, không phải HTTP status: `28` là timeout, `56` là lỗi nhận dữ liệu. `Discord REST HTTP` ghi `status` thực tế và `discord_code` (ví dụ `10062` = interaction không còn hợp lệ). Các tiền tố `HTTP 28:` cũ vẫn được giữ cho tương thích, kể cả ở log dịch vụ khác.
- `dns_ms`, `connect_ms`, `tls_ms`, `first_byte_ms`, `total_ms` là các mốc **tích lũy** của libcurl từ đầu lần truyền, không phải thời gian riêng của từng phase. Kết nối tái sử dụng hoặc phase chưa hoàn thành có thể cho mốc 0; `None` là không có số liệu. Log `Gateway socket.connect` giúp đối chiếu DNS/TCP/TLS với thời gian cả attempt.
- Initial response của interaction phải tới Discord trước hạn 3 giây. Bot dành tối đa khoảng 2,5 giây trừ tuổi snowflake và thời gian xếp hàng; pool ACK tách khỏi thực thi AI/lệnh chậm. `interaction_expired`/`interaction_admission` báo công việc hết hạn/hàng đợi tiếp nhận đầy. Khi hết chỗ thực thi, bot trả lời riêng tư rằng đang bận nếu còn thời gian. Callback timeout/`10062`/`40060` không được gửi lại bằng một initial response thứ hai.
- Gửi tin nhắn kênh dùng một nonce và `enforce_nonce` cho tối đa một lần retry transport `28`/`56`; reaction PUT cũng có retry hữu hạn. Ngân sách tổng khoảng 25 giây gồm cả chờ rate limit; các phản hồi 429 rõ ràng vẫn được thử tối đa 5 lần trong ngân sách này. Không replay cả lượt chơi, callback, followup, upload hay POST tùy ý. Đây không phải hàng đợi giao tin bền vững: khi mạng lỗi kéo dài, phản hồi vẫn có thể thất bại.

Nếu Discord và các dịch vụ khác đồng thời timeout, đối chiếu thời điểm với tình trạng mạng/DNS, CPU/RAM và log hệ thống VPS; kiểm tra binary/version đang chạy và `curl --version` (resolver backend, TLS). Không tự tắt xác minh TLS hay ép đổi IP để che lỗi. Sau cập nhật, theo dõi `/api/status`, `resumed`, thời gian phục hồi và thử `/ping`, AI công khai/riêng tư, autocomplete, nút duyệt và trò chơi trên bot test; không lấy tiêu chí “không còn reconnect” làm bằng chứng bot ổn định.

Khi chia sẻ, chỉ gửi đoạn liên quan, kèm múi giờ nếu log PM2 dùng giờ địa phương. Không gửi `.env`, token hay output chứa biến môi trường.

### Cài mã nguồn và cơ sở dữ liệu

Trên Ubuntu 24.04, cài thư viện hệ thống nếu máy chưa có:

```bash
sudo apt install libcurl4t64 libssl3t64 libcairo2 fonts-dejavu-core ca-certificates
```

Chạy các lệnh sau từ thư mục chứa `Cargo.toml`:

```bash
cp .env.example .env
cargo build --release --locked --offline
```

Điền `BOT_TOKEN`, `SUPABASE_URL` và `SUPABASE_KEY` vào `.env`. Nếu đã triển khai OrenjiNeko, dùng bộ biến môi trường và cơ sở dữ liệu hiện tại. Bản Rust đọc cùng các bảng, khoá và kiểu dữ liệu. Với cơ sở dữ liệu mới, mở Supabase SQL Editor và chạy [schema.sql](supabase/schema.sql). Schema có ghi chú cho các bản Supabase cũ còn dùng khoá chính `guild_id` trên `guild_config`. Với database đã có từ trước, chạy khối hàm `increment_stat` ở cuối schema trước khi chạy bản mới; khối này chạy độc lập được. Nếu chưa chạy, bot vẫn chơi bình thường: bộ đếm được giữ trong RAM và ghi bù khi hàm có mặt (log báo `PGRST202`).

```bash
./target/release/orenjineko
```

Bot nạp dữ liệu từ Supabase, mở web server rồi kết nối Discord và đồng bộ slash command. API trạng thái hiển thị `booting` cho đến khi Gateway sẵn sàng. Nếu bảng `words` rỗng, bot tải và seed từ điển từ GitHub. Các lần sau bot nạp từ Supabase.

Nếu Data API trả `permission denied for table words`, kiểm tra `SUPABASE_URL` và `SUPABASE_KEY` thuộc cùng project. Lấy **Secret key** (`sb_secret_…`) hoặc khóa **`service_role`** cũ trong **Settings → API Keys**. Biến được export trong shell có ưu tiên cao hơn `.env`. Nếu khóa đúng và lỗi vẫn còn, chạy các lệnh `GRANT` cuối [schema.sql](supabase/schema.sql) trong Supabase SQL Editor. Các lệnh cấp quyền cho vai trò `service_role` trên các bảng bot dùng. [Tài liệu Supabase về quyền Data API](https://supabase.com/kb/troubleshooting/database-api-42501-errors)

## Biến môi trường

Tham khảo [`.env.example`](.env.example). Không cần cấu hình AI để sử dụng các trò chơi.

| Biến | Ý nghĩa / mặc định |
| --- | --- |
| `BOT_TOKEN` | Token bot Discord, bắt buộc. |
| `SUPABASE_URL` | URL project Supabase, bắt buộc. |
| `SUPABASE_KEY` | Secret key (`sb_secret_…`) hoặc khóa `service_role` của Supabase, bắt buộc. |
| `REPORT_CHANNEL` | ID kênh duyệt từ và công cụ vận hành; tuỳ chọn. |
| `CORRECT_EMOJI` | Emoji phản hồi lượt đúng; mặc định `✅`. |
| `WRONG_EMOJI` | Emoji phản hồi lượt sai; mặc định `❌`. |
| `PORT` | Cổng HTTP, lắng nghe trên `0.0.0.0`; mặc định `3000 + SHARD_ID` (tức `3000` khi chỉ có một shard). |
| `SHARD_ID` | Số thứ tự shard của tiến trình này, từ `0` đến `SHARD_COUNT - 1`; mặc định `0`. |
| `SHARD_COUNT` | Tổng số shard; mặc định `1`. Giá trị sai (không phải số, `SHARD_ID >= SHARD_COUNT`) làm bot dừng ngay khi khởi động thay vì đoán một giá trị mặc định. |
| `SYNC_INTERVAL_SECS` | Chu kỳ đồng bộ lại cache RAM từ Supabase, tính bằng giây; mặc định `600`, giá trị hợp lệ `1`–`86400` (giá trị khác dùng mặc định). |
| `AI_BASE_URL` | Base URL API tương thích OpenAI; mặc định `https://api.openai.com/v1`. |
| `AI_API_KEY` | Khoá API của nhà cung cấp; cần khi dùng OpenAI, có thể bỏ trống nếu API local không yêu cầu xác thực. |
| `AI_MODEL` | Tên model; mặc định `gpt-4o-mini`. |
| `AI_SYSTEM_PROMPT` | Chỉ dẫn hệ thống mặc định; nếu bỏ trống, dùng trợ lý tiếng Việt trả lời ngắn gọn. |
| `AI_TIMEOUT_MS` | Timeout gọi AI tính bằng mili giây; mặc định `30000`, giá trị rỗng hoặc không phải số dương sẽ dùng mặc định. |

AI qua `/ai` và mention chỉ được bật khi `AI_BASE_URL` hoặc `AI_API_KEY` có giá trị. Base URL là địa chỉ trước `/chat/completions`, không phải URL endpoint đầy đủ; dấu `/` cuối được tự loại bỏ.

Ví dụ cấu hình AI qua OpenAI:

```dotenv
AI_BASE_URL=https://api.openai.com/v1
AI_API_KEY=your_api_key
AI_MODEL=gpt-4o-mini
AI_TIMEOUT_MS=30000
```

Có thể dùng endpoint tương thích từ provider khác, proxy hoặc model local; đặt `AI_BASE_URL` và `AI_MODEL` theo dịch vụ đó.

## Các lệnh

Các ví dụ dùng tên tham số của slash command; với tham số có lựa chọn, chọn giá trị tương ứng trong giao diện Discord.

| Lệnh | Chức năng | Điều kiện |
| --- | --- | --- |
| `/help` | Hướng dẫn sử dụng OrenjiNeko. | Thành viên sử dụng được lệnh. |
| `/set-channel channel:#kênh [bot_mode]` | Chọn kênh và chế độ nối từ hoặc đếm số. | `MANAGE_GUILD`. |
| `/unset-channel channel:#kênh` | Xoá cấu hình và trạng thái trò chơi của kênh. | `MANAGE_GUILD`. |
| `!start` | Bắt đầu ván nối từ nếu chưa có ván. | Gửi được tin nhắn trong kênh nối từ. |
| `!stop` | Kết thúc ván nối từ đang chạy và bắt đầu ván mới. | Gửi được tin nhắn trong kênh nối từ. |
| `/rank` | Bảng xếp hạng nối từ của máy chủ. | Dùng trong máy chủ. |
| `/me` | Thống kê nối từ cá nhân trong máy chủ. | Dùng trong máy chủ. |
| `/stats` | Thống kê toàn bot. | Thành viên sử dụng được lệnh. |
| `/server` | Thông tin máy chủ và trạng thái Premium. | Dùng trong máy chủ. |
| `/ping` | Độ trễ phản hồi và WebSocket. | Thành viên sử dụng được lệnh. |
| `/report word:<từ> [reason:<lý do>] [type]` | Báo cáo từ (`report`, mặc định) hoặc đề xuất từ mới (`add`). | Đã cấu hình `REPORT_CHANNEL`. |
| `/unblacklist word:<từ> [action]` | Kiểm tra (`check`, mặc định) hoặc gỡ từ khỏi danh sách đen (`remove`). | Trong `REPORT_CHANNEL`; thao tác gỡ cần `MANAGE_GUILD`. |
| `/broadcast message:<nội dung>` | Gửi thông báo đến các kênh nối từ và đếm số đã cấu hình. | Trong `REPORT_CHANNEL`; mọi thành viên có quyền dùng lệnh tại đó đều dùng được. |
| `/leave [guild:<máy chủ>]` | Xoá dữ liệu của máy chủ được chọn rồi cho bot rời. | `MANAGE_GUILD`; tuỳ chọn `guild` chỉ dùng trong `REPORT_CHANNEL`. |
| `/ai message:<câu hỏi> [system:<chỉ dẫn>] [visible:false]` | Chat AI với ngữ cảnh từ kênh hiện tại. | Đã cấu hình AI; bot đọc được lịch sử kênh. |
| `@orenjineko <câu hỏi>` | Dùng cùng luồng AI như `/ai`, luôn trả lời công khai và dùng chỉ dẫn hệ thống mặc định. | Mention thật bot trên Discord; chỉ trong kênh máy chủ, không dùng trong DM; đã cấu hình AI và bot đọc được lịch sử kênh. |

### Nối từ

Dùng `/set-channel` và chọn **Nối từ (False)**, hoặc bỏ trống `bot_mode`. Chọn **Nối từ với bot (True)** để bot tự nối tiếp sau mỗi lượt hợp lệ của thành viên, rồi gõ `!start` trong kênh chơi.

Mỗi lượt gửi một cụm đúng **2 tiếng**, tiếng đầu trùng tiếng cuối của từ trước. Ví dụ: `học sinh` → `sinh nhật` → `nhật ký`. Không được đi hai lượt liên tiếp hoặc dùng lại từ trong cùng ván. Từ phải có trong từ điển và không thuộc danh sách đen. Nếu không còn từ hợp lệ để nối, người đi cuối thắng và bot tự bắt đầu ván mới.

`!stop` đặt lại ván đang chơi và mở ván mới. Theo logic hiện tại, lệnh này **không yêu cầu quyền quản trị**; thành viên gửi được tin nhắn trong kênh đều có thể dùng.

### Đếm số

Dùng `/set-channel` và chọn **Đếm số** trong `bot_mode`. Không cần `!start`. Gửi số nguyên tăng dần `1`, `2`, `3`… và đổi người sau mỗi lượt đúng.

Đếm sai, gửi số âm hoặc thập phân, hoặc một người đếm hai lần liên tiếp sẽ đặt lại số về **0**. Sau khi đặt lại, bất kỳ ai cũng có thể gửi `1`. Tin nhắn không phải số được bỏ qua. Trò chơi không có xếp hạng và không cộng thống kê nối từ.

Số hiện tại và người đếm gần nhất được lưu ngay vào Supabase, nạp lại khi khởi động. Chọn lại **Đếm số** giữ nguyên số đang đếm. `/unset-channel` xoá cấu hình và số đã lưu. Chọn một chế độ khác bằng `/set-channel` thay thế trò chơi đang được cấu hình trong kênh.

### Báo cáo từ và công cụ vận hành

`/report` nhận cụm đúng 2 tiếng. Loại `report` dùng cho từ đã có trong từ điển; `add` dùng để đề xuất từ chưa có. Bot gửi từ, lý do và thông tin người gửi/máy chủ tới `REPORT_CHANNEL` để duyệt; từ được chấp nhận cập nhật từ điển hoặc danh sách đen dùng chung. Bot có thể nhắn riêng kết quả cho người gửi.

Các phiếu còn chờ từ bản cũ vẫn duyệt được. Bot gửi DM kết quả cho các phiếu tạo từ bản Rust vì nút duyệt của các phiếu này lưu ID người gửi.

`/broadcast` gửi cùng nội dung tới tất cả kênh trò chơi đã cấu hình, loại trùng theo channel ID và không phát ping user, role hay `@everyone`. Kết quả gửi thành công/thất bại chỉ hiển thị cho người gọi. Vì mọi thành viên trong `REPORT_CHANNEL` có thể dùng công cụ này, hãy cấp quyền truy cập kênh phù hợp.

### Rời máy chủ và xoá dữ liệu

`/leave` không có tuỳ chọn sẽ xử lý máy chủ hiện tại. Trong `REPORT_CHANNEL`, tuỳ chọn `guild` cho phép chọn máy chủ từ autocomplete, nhập ID Discord 17–20 chữ số hoặc tên đầy đủ duy nhất. Tên trùng phải chọn gợi ý có ID hoặc nhập ID. Quyền `MANAGE_GUILD` được kiểm tra tại máy chủ gọi lệnh; bot phải truy cập được máy chủ đích.

Bot chặn lượt mới của máy chủ đích, chờ các lượt đang xử lý xong rồi xoá cấu hình kênh, trạng thái nối từ/đếm số, bảng xếp hạng và Premium trước khi rời. Nếu xoá thất bại, bot chưa rời; có thể gọi lại với cùng máy chủ để hoàn tất. Từ điển, danh sách đen và thống kê toàn cục không bị xoá. Kick bot trực tiếp không kích hoạt quy trình xoá này; `/unset-channel` cũng không xoá bảng xếp hạng của máy chủ.

### Trò chuyện với AI

Dùng `/ai message:<câu hỏi>` hoặc gửi `@orenjineko <câu hỏi>` với **mention thật bot trên Discord** (chọn bot trong danh sách mention, không chỉ gõ tên dạng văn bản). Mention chỉ hoạt động trong **kênh máy chủ**, không dùng trong DM, và chạy cùng luồng AI như `/ai`. Nếu chỉ mention bot mà không có câu hỏi, bot trả hướng dẫn sử dụng, **không gọi nhà cung cấp AI**.

Cả hai cách gửi câu hỏi, chỉ dẫn hệ thống và ngữ cảnh từ tối đa **10 tin nhắn gần nhất** trước lệnh hoặc tin nhắn mention trong kênh tới nhà cung cấp AI. Ngữ cảnh có thể gồm tên hiển thị, tin nhắn của thành viên khác và cả câu hỏi lẫn câu trả lời AI công khai trước đó. Nếu câu trả lời dài, bot chỉ đọc các phần còn trong 10 tin nhắn này. Phản hồi riêng tư (`visible:false`) không được dùng làm ngữ cảnh cho lần hỏi sau. Bot gửi tối đa **4 ảnh mới nhất trong ngữ cảnh lịch sử này** qua URL từ attachment, embed hoặc link preview.

Mention luôn dùng **chỉ dẫn hệ thống mặc định** (`AI_SYSTEM_PROMPT`, hoặc mặc định tích hợp nếu không cấu hình) và câu hỏi/câu trả lời **luôn công khai trong kênh**. Muốn tuỳ chỉnh chỉ dẫn hệ thống hoặc nhận phản hồi riêng tư, dùng `/ai` với `system:<chỉ dẫn>` hoặc `visible:false`. Với `/ai`, câu hỏi và câu trả lời **công khai mặc định**; `visible:false` chỉ giới hạn người thấy phản hồi trên Discord, vẫn gửi cùng ngữ cảnh tới provider. Không đưa dữ liệu nhạy cảm hoặc nội dung không có quyền chia sẻ vào câu hỏi và ngữ cảnh.

Câu trả lời được cập nhật dần khi streaming và tách thành nhiều tin nhắn nếu dài. Provider trả kết quả không streaming vẫn được hỗ trợ; một số lỗi do model không nhận ảnh sẽ được thử lại bằng văn bản kèm thông báo. Nội dung AI có thể sai, cần kiểm tra trước khi sử dụng. Chi tiết xử lý và lưu giữ dữ liệu xem [Privacy Policy](PRIVACY_POLICY.md).

Khi câu trả lời có LaTeX, bot tự gửi thêm **ảnh preview công thức** sau khi streaming kết thúc, đồng thời giữ nguyên văn bản gốc để sao chép. Hỗ trợ `$...$`, `$$...$$`, `\(...\)`, `\[...\]` và code block `latex`/`math`; bỏ qua code block thông thường, inline code và công thức trùng. Bot dựng bố cục LaTeX trong Rust và xuất PNG bằng Cairo. Preview hỗ trợ phân số, căn, chỉ số, ma trận, các nhóm công thức phổ biến, ký hiệu toán và macro theo từng công thức. Bộ dựng ảnh hỗ trợ một tập con cú pháp TeX. `visible:false` cũng áp dụng cho ảnh. Mỗi câu trả lời preview tối đa **12 công thức**, mỗi công thức tối đa **2000 ký tự**. Công thức sai, dùng cú pháp chưa hỗ trợ hoặc vượt giới hạn sẽ được bỏ qua kèm thông báo, không làm mất nội dung trả lời. Khi stream bị ngắt, bot vẫn preview các công thức đã hoàn chỉnh trong phần nhận được.

## Trang web và API

Web server dùng `PORT` (mặc định `3000 + SHARD_ID`). Khi chạy tại máy cá nhân, mở `http://localhost:3000`; khi triển khai, dùng tên miền của dịch vụ đang chạy bot.

| Đường dẫn | Nội dung |
| --- | --- |
| `/` | Trạng thái bot, số máy chủ, uptime và thống kê tổng hợp. |
| `/health` | Health check trả `{ "status": "ok" }` khi web server đã mở. |
| `/api/status` | Trạng thái và thống kê dạng JSON. |
| `/suggest` | Giao diện tra từ có thể nối tiếp. |
| `/invite` | Chuyển đến Discord để thêm bot đang chạy vào máy chủ. |
| `/api/suggest?word=học%20sinh` | Danh sách từ nối tiếp dạng JSON; thiếu hoặc rỗng `word` trả HTTP 400. |
| `/privacy-policy` | Privacy Policy bằng tiếng Anh. |
| `/terms-of-service` | Terms of Service bằng tiếng Anh. |

Bản build nhúng hai tài liệu [`PRIVACY_POLICY.md`](PRIVACY_POLICY.md) và [`TERMS_OF_SERVICE.md`](TERMS_OF_SERVICE.md). Khi sửa tài liệu, build lại và chạy binary mới để cập nhật trang web. Sau khi triển khai, có thể dùng URL công khai tương ứng để cấu hình các liên kết chính sách cho ứng dụng Discord.

## Triển khai và failover

Dùng [bản phát hành Linux cho VPS Debian 12](#deploy-từ-github-release) hoặc tự build trên môi trường có cùng ABI với máy chạy. Dùng `/health` để kiểm tra HTTP và `/api/status` để kiểm tra trạng thái kết nối Discord.

Mỗi instance giữ cache RAM riêng và kéo lại toàn bộ dữ liệu từ Supabase mỗi `SYNC_INTERVAL_SECS` giây (mặc định 10 phút). Thay đổi thực hiện ngoài bot, ví dụ thêm hoặc xoá hàng `premium_guilds` trong SQL Editor, có hiệu lực trong khoảng đó mà không cần khởi động lại. Lần đồng bộ lấy Supabase làm chuẩn: hàng không còn trong database bị xoá khỏi RAM, còn dữ liệu bot vừa ghi trong lúc đang đọc được giữ nguyên. Nếu một lần đồng bộ lỗi (mạng, Supabase trả `500`, từ điển rỗng) thì bỏ cả đợt, giữ RAM nguyên vẹn và thử lại ở chu kỳ sau.

### Sharding

Bot chạy được nhiều tiến trình, mỗi tiến trình phụ trách một shard Discord và cùng dùng một Supabase. Discord chia máy chủ theo `(guild_id >> 22) % SHARD_COUNT`; mỗi tiến trình chỉ nhận tin nhắn và lệnh của các máy chủ thuộc shard của mình. Với một máy chủ nhỏ (dưới 2500 máy chủ) không cần bật sharding; để mặc định `SHARD_COUNT=1`.

Quy tắc bắt buộc:

- Mỗi `SHARD_ID` chỉ chạy **đúng một tiến trình**. `rankings` và `game_state` được cập nhật theo kiểu đọc-sửa-ghi trên từng máy chủ, nên mỗi máy chủ phải có đúng một chủ. Hai tiến trình cùng `SHARD_ID` cùng nhận mọi sự kiện, trả lời hai lần và ghi đè dữ liệu của nhau. Khi chuyển VPS hoặc khởi động lại, dừng tiến trình cũ trước (PM2 làm việc này với `restart`).
- Mọi tiến trình dùng chung một `SHARD_COUNT`. Khi đổi `SHARD_COUNT`, **dừng tất cả shard rồi mới khởi động lại**; nếu chạy lẫn hai giá trị, một máy chủ có thể thuộc hai tiến trình cùng lúc.
- Số shard tối thiểu do Discord yêu cầu. Bot ghi log số shard Discord khuyến nghị lúc khởi động và cảnh báo nếu `SHARD_COUNT` thấp hơn; khi đó Discord có thể đóng kết nối với mã `4011` (bot báo cần tăng `SHARD_COUNT`).
- Mỗi tiến trình cần `PORT` riêng nếu cùng máy. Để `PORT` trống để dùng `3000 + SHARD_ID`.

Ví dụ chạy 3 shard bằng PM2, cùng một `.env` (để trống `PORT`, `SHARD_ID`, `SHARD_COUNT` trong file):

```bash
for id in 0 1 2; do
  SHARD_ID=$id SHARD_COUNT=3 pm2 start "$PWD/orenjineko" --name "orenjineko-$id" \
    --interpreter none --cwd "$PWD" --kill-timeout 60000
done
pm2 save
curl -fsS http://127.0.0.1:3001/api/status   # shard 1, có trường "shard"
```

Cách các tiến trình phối hợp:

- **Dữ liệu**: mỗi tiến trình nạp và đồng bộ định kỳ **toàn bộ** Supabase, không chỉ phần của shard mình. Nhờ vậy `/stats`, `/broadcast`, từ điển và Premium thấy cùng một dữ liệu ở mọi shard; dữ liệu do shard khác ghi có hiệu lực trong khoảng `SYNC_INTERVAL_SECS`. Lần đồng bộ đầu tiên của shard `n` được dời thêm `n / SHARD_COUNT` chu kỳ để các shard không đọc Supabase cùng lúc.
- **Bộ đếm** `query`, `word_played`, `round_played` cộng dồn nguyên tử bằng `increment_stat`, nên cộng tổng đúng dù nhiều shard cùng ghi.
- **Kết nối Discord**: shard `n` đợi `(n / max_concurrency) × 5` giây trước lần IDENTIFY đầu tiên để không vượt giới hạn IDENTIFY của Discord, nên khởi động lại một shard đơn lẻ cũng có độ trễ này. Chỉ shard `0` đăng ký slash command toàn cục. Tin nhắn trong máy chủ được chia đều cho các luồng xử lý bên trong mỗi shard.
- **Tổng số máy chủ** ở `/stats` và `/api/status` lấy từ Discord (`approximate_guild_count`, làm mới mỗi chu kỳ đồng bộ). Trước lần làm mới đầu, hoặc nếu Discord không trả về, số này chỉ gồm máy chủ của shard hiện tại. `/api/status` có thêm `shard` (`id`, `count`, số máy chủ của shard này).
- **Lệnh liên shard**: `/broadcast` gửi qua REST nên tới được kênh ở mọi shard. `/leave guild:<ID>` cũng chạy được với máy chủ thuộc shard khác (autocomplete và tìm theo tên chỉ gồm máy chủ của shard hiện tại, hãy nhập ID); dữ liệu trong RAM của shard kia được dọn ở lần đồng bộ kế tiếp.
- **Tin nhắn riêng (DM)** do Discord chuyển cho shard `0`.

Khi chạy một tiến trình duy nhất, quy tắc trên vẫn đúng: chỉ một instance hoạt động tại một thời điểm. Khi chuyển VPS, dừng instance cũ trước rồi khởi động instance mới; bot mới nạp lại state từ cùng Supabase. Việc sao lưu và khôi phục dữ liệu thực hiện trên cơ sở dữ liệu; không dựa vào thư mục `data/` cũ.

## Cấu trúc dự án và dữ liệu

| Đường dẫn | Vai trò |
| --- | --- |
| `src/main.rs` | Khởi động, điều phối thao tác theo máy chủ và xử lý tín hiệu dừng. |
| `src/gateway.rs` | Kết nối Discord Gateway, giữ phiên, cập nhật cache và định tuyến sự kiện. |
| `src/discord.rs` | Discord REST, phản hồi tương tác và tính quyền trong kênh. |
| `src/commands.rs` | 13 slash command, autocomplete và nút duyệt từ. |
| `src/game.rs` | Lệnh prefix và xử lý lượt nối từ/đếm số. |
| `src/store.rs` | Supabase PostgREST, cache trạng thái, đồng bộ định kỳ từ Supabase (`resync`), thống kê và từ điển. |
| `src/ai.rs` | Ngữ cảnh AI, ảnh, SSE và hiển thị câu trả lời. |
| `src/latex.rs` | Phân tích và dựng preview PNG công thức. |
| `src/web.rs` | Web server HTTP, API trạng thái, tra từ và hai trang chính sách. |
| `supabase/schema.sql` | Schema tương thích OrenjiNeko và ghi chú migration. |

| Bảng Supabase | Dữ liệu |
| --- | --- |
| `words` | Từ điển chính, seed từ GitHub nếu rỗng. |
| `report_words` | Danh sách đen dùng chung. |
| `guild_config` | Kênh nối từ và chế độ bot, khoá chính `channel_id`. |
| `game_state` | Trạng thái ván nối từ theo kênh. |
| `counting_channels` | Kênh đếm số, số hiện tại và người đếm gần nhất. |
| `rankings` | Xếp hạng theo máy chủ/người dùng; `true_count` lưu số từ đúng. |
| `global_stats` | Các bộ đếm `query`, `word_played`, `round_played`. |
| `premium_guilds` | ID máy chủ Premium. |

Bot nạp dữ liệu vào RAM khi khởi động và lưu các lượt chơi qua Supabase. Ba bộ đếm `query`, `word_played`, `round_played` được cộng dồn bằng hàm SQL nguyên tử `increment_stat` (RPC), nên nhiều tiến trình không ghi đè số của nhau; `query` gom trong RAM và ghi mỗi 60 giây hoặc khi nhận `SIGINT`/`SIGTERM`, hai bộ đếm còn lại ghi ngay sau mỗi lượt. Ghi bộ đếm lỗi thì phần chưa ghi được giữ lại và gửi bù ở lần sau; nếu yêu cầu hết thời gian chờ sau khi server đã ghi xong thì lần gửi lại có thể đếm đôi. Khi có lỗi ghi dữ liệu khác, cache chỉ cập nhật các hàng đã được Supabase xác nhận. Cứ mỗi `SYNC_INTERVAL_SECS` giây bot đọc lại toàn bộ 8 bảng (phân trang theo khoá, không dùng offset để không bỏ sót hàng khi dữ liệu đang thay đổi) rồi đối chiếu với RAM. Từ điển trò chơi lấy từ bảng `words` sau khi trừ các mục trong `report_words`.

## Kiểm tra mã nguồn

```bash
cargo fmt --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
```

Các bài kiểm thử chạy với dữ liệu nội bộ và không cần tài khoản Discord, Supabase hoặc AI.

## Nguồn ngữ liệu và ghi nhận

- Dự án gốc: [lvdat/bot-noi-tu](https://github.com/lvdat/bot-noi-tu).
- Từ điển chính: [undertheseanlp/dictionary](https://github.com/undertheseanlp/dictionary), lọc cụm 2 tiếng phù hợp với trò chơi.
- Từ đóng góp được dùng khi seed: [lvdat/phobo-contribute-words](https://github.com/lvdat/phobo-contribute-words).

Các nguồn seed thực tế được cấu hình trong [`src/store.rs`](src/store.rs). Repository hiện tại của OrenjiNeko là [hakolilim/orenjineko](https://github.com/hakolilim/orenjineko).
