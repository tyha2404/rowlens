# Quy trình phát triển: SDD + TDD

Rowlens dùng [GitHub Spec Kit](https://github.com/github/spec-kit) cho SDD (viết đặc tả trước) và `scripts/tdd.sh` cho TDD (viết test
trước). SDD quyết định **làm gì**; mỗi kịch bản nghiệm thu trong đặc tả trở thành test, và TDD quyết định **viết code thế nào**.

## Sơ đồ

```mermaid
flowchart TD
    start(["Có việc cần làm"]) --> kind{"Loại việc?"}
    kind -- "tính năng mới,<br/>đổi hành vi" --> specify
    kind -- "sửa lỗi" --> bugRed
    kind -- "refactor" --> charac
    kind -- "tài liệu, đóng gói,<br/>chỉnh giao diện thuần tuý" --> direct["Làm trực tiếp"]

    subgraph SDD ["PHẦN 1 · SDD: làm gì"]
        constitution[["constitution.md<br/>nguyên tắc cho mọi bước"]] -.-> specify
        specify["1 · /speckit-specify<br/>→ spec.md<br/>user story, kịch bản nghiệm thu"] --> clear{"Còn mơ hồ?"}
        clear -- "có" --> clarify["2 · /speckit-clarify<br/>→ cập nhật spec.md"]
        clarify --> g1
        clear -- "không" --> g1{"BẠN DUYỆT<br/>spec"}
        g1 -- "sửa" --> specify
        g1 -- "đạt" --> plan["3 · /speckit-plan<br/>→ plan.md<br/>Test Strategy: cấp test, CSDL"]
        plan --> g2{"BẠN DUYỆT<br/>plan"}
        g2 -- "sửa" --> plan
        g2 -- "đạt" --> tasks["4 · /speckit-tasks<br/>→ tasks.md<br/>test đứng trước code"]
        tasks --> analyze["5 · /speckit-analyze<br/>tìm mâu thuẫn spec, plan, tasks"]
        analyze --> g3{"BẠN DUYỆT<br/>tasks"}
        g3 -- "sửa" --> tasks
    end

    g3 -- "đạt" --> e2eRed

    subgraph TDD ["PHẦN 2 · TDD: làm thế nào (6 · /speckit-implement, ghi vào tdd.md)"]
        e2eRed["Viết E2E test của story<br/>tdd.sh red → ĐỎ, để đỏ"] --> level{"Hành vi kế tiếp<br/>ở cấp nào?"}
        level -- "logic" --> unit["Viết UNIT test"]
        level -- "driver, SQL,<br/>nhiều crate" --> integ["Viết INTEGRATION test<br/>trên CSDL thật"]
        unit --> red["RED · tdd.sh red<br/>test phải thất bại đúng lý do"]
        integ --> red
        red --> green["GREEN · tdd.sh green<br/>code tối thiểu để test đạt"]
        green --> refactor["REFACTOR<br/>dọn code, test vẫn xanh"]
        refactor --> more{"Story còn<br/>hành vi?"}
        more -- "còn" --> level
        more -- "hết" --> view["Dựng giao diện"]
        view --> e2eGreen["E2E test của story<br/>tdd.sh green → XANH"]
        e2eGreen --> stories{"Còn story?"}
        stories -- "còn" --> e2eRed
    end

    stories -- "hết" --> converge

    subgraph VERIFY ["PHẦN 3 · Kiểm tra: code có đúng spec không"]
        converge["7 · /speckit-converge<br/>so code và test với spec"] --> gap{"Còn thiếu?"}
        gap -- "đủ" --> gate["8 · tdd.sh gate<br/>đủ đỏ, xanh và 3 cấp test<br/>fmt, license, clippy<br/>mọi test trên mọi CSDL"]
        gate --> pass{"Đạt?"}
    end

    gap -- "thiếu: thêm task" --> e2eRed
    pass -- "lỗi: sửa" --> gate
    pass -- "đạt" --> done(["XONG<br/>SPEC.md, README, CHANGELOG đã cập nhật<br/>báo cáo phần đã và chưa xem tay"])

    subgraph SHORT ["ĐƯỜNG NGẮN · không cần spec"]
        bugRed["Viết test tái hiện lỗi<br/>cargo test → ĐỎ"] --> bugGreen["Sửa lỗi → XANH"]
        charac["Thiếu test thì viết<br/>test Characterize → XANH"] --> reshape["Đổi cấu trúc<br/>test vẫn XANH"]
        bugGreen --> ci["fmt, clippy,<br/>cargo test --workspace"]
        reshape --> ci
    end

    ci --> done
    direct --> done

    classDef human fill:#fde68a,stroke:#b45309,color:#111
    classDef bad fill:#fecaca,stroke:#b91c1c,color:#111
    classDef good fill:#bbf7d0,stroke:#15803d,color:#111
    class g1,g2,g3 human
    class e2eRed,red,bugRed bad
    class e2eGreen,green,bugGreen,done good
```

Vàng là chỗ bạn duyệt, đỏ là test phải thất bại, xanh là test phải đạt.

## Ba cấp test

| Cấp | Kiểm tra gì | Nằm ở đâu | Database |
|---|---|---|---|
| **Unit** | Một phần logic riêng lẻ | cùng file với code, trong crate thư viện | Không |
| **Integration** | Các crate chạy với nhau: driver, introspect, transfer, SQL sinh ra | `crates/<crate>/tests/` | Mọi CSDL mà tính năng hỗ trợ |
| **E2E** | Đường đi của người dùng: bấm và gõ trên giao diện thật, rồi kiểm tra cả màn hình lẫn dữ liệu | `crates/rowlens-app/src/*_ui_tests.rs` | Thường là SQLite; thêm CSDL khác nếu giao diện khác nhau |

- Mỗi tính năng cần cả ba cấp, và mỗi user story có ít nhất một e2e test.
- Muốn bỏ một cấp, ghi lý do thành một dòng riêng trong `plan.md` để bạn duyệt: `No integration tests: <lý do>`, hoặc cho một story:
  `No e2e tests (US2): <lý do>`. Không có dòng này thì `scripts/tdd.sh check` báo lỗi.
- E2E chạy trong cửa sổ test của GPUI, không phải bản ứng dụng đã đóng gói. Menu hệ thống, hộp thoại chọn file và hình thức hiển thị
  vẫn phải xem tay (cấp `manual` trong plan).

## Chuẩn bị (một lần mỗi máy)

```sh
uv tool install specify-cli      # cần uv và Python 3.11+
```

Mọi thứ khác đã nằm trong repo. Test database cần Docker.

## Cách 1: từng bước trong Claude Code (nên dùng)

| Bước | Lệnh | Kết quả | Bạn xem gì |
|---|---|---|---|
| 1 | `/speckit-specify <mô tả tính năng>` | `specs/NNN-ten/spec.md` | Mỗi kịch bản có kiểm chứng được bằng test không |
| 2 | `/speckit-clarify` (khi còn chỗ mơ hồ) | cập nhật `spec.md` | |
| 3 | `/speckit-plan` | `plan.md` | Bảng Test Strategy: đủ kịch bản, đúng cấp test, đúng CSDL |
| 4 | `/speckit-tasks` | `tasks.md` | Mỗi story mở đầu bằng e2e test, rồi các cặp test và code |
| 5 | `/speckit-analyze` | báo cáo | Mâu thuẫn giữa spec, plan, tasks |
| 6 | `/speckit-implement` | code và `tdd.md` | |
| 7 | `/speckit-converge` | thêm task còn thiếu | Lặp lại 6 và 7 tới khi báo `Converged` |
| 8 | `scripts/tdd.sh gate` | đạt hoặc lỗi | |

## Cách 2: chạy cả chuỗi từ terminal

```sh
specify workflow run rowlens-feature -i spec="Mô tả tính năng"
specify workflow status <run_id>
specify workflow resume <run_id>     # tiếp tục sau khi dừng ở cổng duyệt hoặc bị lỗi
```

Cách này gọi `claude -p` cho từng bước và dừng ở ba cổng duyệt. Bước cuối chạy `scripts/tdd.sh gate`. Chọn `reject` ở một cổng
sẽ dừng hẳn lần chạy; muốn sửa rồi đi tiếp thì dùng Cách 1.

`claude -p` không hỏi quyền được, nên thao tác nào chưa được cho phép sẽ bị từ chối. Bạn tự chọn quyền cho lần chạy đó, ví dụ cho sửa file
và chạy `cargo` cùng script của dự án:

```sh
export SPECKIT_INTEGRATION_CLAUDE_EXTRA_ARGS='--permission-mode acceptEdits --allowedTools "Bash(cargo *)" "Bash(scripts/*)" "Bash(.specify/scripts/*)"'
```

## Vòng TDD

```sh
scripts/tdd.sh red   T004 -p rowlens-sql split::tests::ten_test   # test mới phải thất bại
scripts/tdd.sh green T004 -p rowlens-sql split::tests::ten_test   # đúng test đó phải đạt
scripts/tdd.sh check                                              # đủ đỏ, xanh và ba cấp test
scripts/tdd.sh gate                                               # check + mọi thứ CI chạy
```

`T004` là mã của task `Test (unit):`, `Test (integration):` hoặc `Test (e2e):` trong `tasks.md`; phần sau là tham số của `cargo test`. Kết quả ghi vào `specs/NNN-ten/tdd.md`.

Script từ chối khi:

- code không biên dịch: thêm hàm rỗng với `todo!()` để test thất bại đúng lý do;
- test mới đã đạt ngay, hoặc không có test nào khớp tên;
- chạy `green` mà chưa từng `red` với cùng lệnh;
- test tự bỏ qua vì database chưa chạy: `eval "$(scripts/test-db.sh up)"` (hoặc `compat`, `mssql`, `nosql`).

Script không biết test thất bại có đúng lý do hay không. Người viết vẫn phải đọc thông báo lỗi.

## Khi nào dùng

| Việc | Quy trình |
|---|---|
| Tính năng mới, hoặc đổi hành vi người dùng thấy | Đủ các bước trên |
| Sửa lỗi | Không cần spec. Viết test tái hiện lỗi, ở cấp mà lỗi lộ ra, thấy nó đỏ, rồi mới sửa |
| Sửa tính năng có trước quy trình này | Xem dòng của nó trong `docs/test-coverage.md`, viết test `Characterize:` cho phần sắp đụng tới mà còn thiếu, rồi mới làm như các dòng khác |
| Refactor | Test hiện có phải đạt trước và sau. Thiếu test thì viết test `Characterize:` trước |
| Tài liệu, đóng gói, chỉnh giao diện thuần tuý | Làm trực tiếp |

## Các file

| File | Vai trò |
|---|---|
| `.specify/memory/constitution.md` | Nguyên tắc mọi tính năng phải theo |
| `specs/NNN-ten/` | Đặc tả, kế hoạch, task và nhật ký TDD của một tính năng |
| `SPEC.md` | Những gì ứng dụng đang làm; cập nhật khi tính năng xong |
| `docs/test-coverage.md` | Mỗi yêu cầu của `SPEC.md` có test nào, còn thiếu gì. `scripts/spec-coverage.py` kiểm tra bảng này, CI cũng chạy |
| `scripts/speckit/` | Nguồn của các mẫu, preset `rowlens-tdd` và workflow `rowlens-feature` |
| `.specify/`, `.claude/skills/speckit-*` | Bản đã cài, do `specify` sinh ra. Đừng sửa tay, trừ constitution |

Sửa trong `scripts/speckit/` rồi chạy `scripts/speckit/install.sh`. Nâng cấp Spec Kit:

```sh
specify self upgrade
specify integration upgrade
scripts/speckit/install.sh
```
