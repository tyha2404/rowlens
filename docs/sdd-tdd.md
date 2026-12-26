# Quy trình phát triển: SDD + TDD

Dự án dùng [GitHub Spec Kit](https://github.com/github/spec-kit) cho SDD (viết đặc tả trước) và `scripts/tdd` cho TDD (viết test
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
        g1 -- "đạt" --> plan["3 · /speckit-plan<br/>→ plan.md<br/>Test Strategy: cấp test, suite"]
        plan --> g2{"BẠN DUYỆT<br/>plan"}
        g2 -- "sửa" --> plan
        g2 -- "đạt" --> tasks["4 · /speckit-tasks<br/>→ tasks.md<br/>test đứng trước code"]
        tasks --> analyze["5 · /speckit-analyze<br/>tìm mâu thuẫn spec, plan, tasks"]
        analyze --> g3{"BẠN DUYỆT<br/>tasks"}
        g3 -- "sửa" --> tasks
    end

    g3 -- "đạt" --> e2eRed

    subgraph TDD ["PHẦN 2 · TDD: làm thế nào (6 · /speckit-implement, ghi vào tdd.md)"]
        e2eRed["Viết E2E test của story<br/>tdd red → ĐỎ, để đỏ"] --> level{"Hành vi kế tiếp<br/>ở cấp nào?"}
        level -- "logic" --> unit["Viết UNIT test"]
        level -- "database, API,<br/>nhiều phần ghép lại" --> integ["Viết INTEGRATION test<br/>với dịch vụ thật"]
        unit --> red["RED · tdd red<br/>test phải thất bại đúng lý do"]
        integ --> red
        red --> green["GREEN · tdd green<br/>code tối thiểu để test đạt"]
        green --> refactor["REFACTOR<br/>dọn code, test vẫn xanh"]
        refactor --> more{"Story còn<br/>hành vi?"}
        more -- "còn" --> level
        more -- "hết" --> view["Nối vào giao diện,<br/>route hoặc lệnh"]
        view --> e2eGreen["E2E test của story<br/>tdd green → XANH"]
        e2eGreen --> stories{"Còn story?"}
        stories -- "còn" --> e2eRed
    end

    stories -- "hết" --> converge

    subgraph VERIFY ["PHẦN 3 · Kiểm tra: code có đúng spec không"]
        converge["7 · /speckit-converge<br/>so code và test với spec"] --> gap{"Còn thiếu?"}
        gap -- "đủ" --> gate["8 · tdd gate<br/>đủ đỏ, xanh và 3 cấp test<br/>linter<br/>mọi suite test"]
        gate --> pass{"Đạt?"}
    end

    gap -- "thiếu: thêm task" --> e2eRed
    pass -- "lỗi: sửa" --> gate
    pass -- "đạt" --> done(["XONG<br/>tài liệu đã cập nhật<br/>báo cáo phần đã và chưa xem tay"])

    subgraph SHORT ["ĐƯỜNG NGẮN · không cần spec"]
        bugRed["Viết test tái hiện lỗi<br/>chạy test → ĐỎ"] --> bugGreen["Sửa lỗi → XANH"]
        charac["Thiếu test thì viết<br/>test Characterize → XANH"] --> reshape["Đổi cấu trúc<br/>test vẫn XANH"]
        bugGreen --> ci["linter và<br/>toàn bộ test"]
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

## Các bước

| Bước | Lệnh trong Claude Code | Kết quả | Bạn xem gì |
|---|---|---|---|
| 1 | `/speckit-specify <mô tả tính năng>` | `specs/NNN-ten/spec.md` | Mỗi kịch bản có kiểm chứng được bằng test không |
| 2 | `/speckit-clarify` (khi còn chỗ mơ hồ) | cập nhật `spec.md` | |
| 3 | `/speckit-plan` | `plan.md` | Bảng Test Strategy: đủ kịch bản, đúng cấp test |
| 4 | `/speckit-tasks` | `tasks.md` | Mỗi story mở đầu bằng e2e test, rồi các cặp test và code |
| 5 | `/speckit-analyze` | báo cáo | Mâu thuẫn giữa spec, plan, tasks |
| 6 | `/speckit-implement` | code và `tdd.md` | |
| 7 | `/speckit-converge` | thêm task còn thiếu | Lặp lại 6 và 7 tới khi báo `Converged` |
| 8 | `scripts/tdd gate` | đạt hoặc lỗi | |

Công cụ khác Claude Code có thể gọi các lệnh này theo cú pháp riêng.

### Khi nào dùng

| Việc | Quy trình |
|---|---|
| Tính năng mới, hoặc đổi hành vi người dùng thấy | Đủ các bước trên |
| Sửa lỗi | Không cần spec. Viết test tái hiện lỗi, thấy nó đỏ, rồi mới sửa: xem mục "Sửa lỗi" bên dưới |
| Refactor | Test hiện có phải đạt trước và sau. Thiếu test thì viết test `Characterize:` trước |
| Tài liệu, đóng gói, chỉnh giao diện thuần tuý | Làm trực tiếp |

## Ba cấp test

| Cấp | Kiểm tra gì |
|---|---|
| **Unit** | Một phần logic riêng lẻ, không có database, mạng hay trình duyệt |
| **Integration** | Các phần chạy với nhau và với dịch vụ thật chúng cần, không mock dịch vụ đó |
| **E2E** | Đường đi của người dùng qua cửa vào thật: trình duyệt, HTTP tới API đang chạy, dòng lệnh |

Mỗi tính năng cần cả ba cấp, và mỗi user story có ít nhất một e2e test. Muốn bỏ một cấp, ghi lý do thành một dòng riêng trong
`plan.md` để bạn duyệt: `No integration tests: <lý do>`, hoặc cho một story: `No e2e tests (US2): <lý do>`.

### Kịch bản và edge case

Trong `spec.md`, mỗi kịch bản nghiệm thu có một mã (`US1/AC1`), mỗi edge case cũng vậy (`EC1`). `scripts/tdd check` báo lỗi khi còn
mã chưa nằm trong task `Test (…):` hay `Characterize:` nào. Muốn bỏ qua thì ghi trong `plan.md` để bạn duyệt: cấp `manual` trong bảng
Test Strategy, hoặc một dòng `No test (EC1): <lý do>`. Spec không có mã nào, viết trước bản 1.0.2, không bị kiểm tra điều này.

Script không biết spec còn sót edge case nào. Khi duyệt spec, hãy nghĩ tới: rỗng, một, rất nhiều; dữ liệu dài nhất và lạ nhất;
cùng một thao tác làm hai lần hoặc hai người làm cùng lúc; không có quyền; mất mạng hoặc dịch vụ hỏng giữa chừng.
Ca tìm ra muộn, ở bước `converge` hay khi xem tay, cũng được thêm vào spec với mã trống tiếp theo.

## Vòng TDD

```sh
scripts/tdd suites                          # các suite của dự án
scripts/tdd red   T004 [@suite] <test>      # test mới phải thất bại
scripts/tdd green T004 [@suite] <test>      # đúng test đó phải đạt
scripts/tdd check                           # đủ đỏ, xanh, ba cấp test và mọi kịch bản
scripts/tdd gate                            # check + linter + mọi suite
scripts/tdd gate --no-feature               # linter + mọi suite, cho CI và việc không có spec
```

`T004` là mã của task `Test (…):` trong `tasks.md`. `<test>` là tham số của framework test. Có nhiều suite thì phải ghi `@suite`:

| Framework | Ví dụ |
|---|---|
| Vitest, Jest | `scripts/tdd red T004 @unit src/cart.test.ts -t "adds an item"` |
| Playwright | `scripts/tdd red T004 @e2e tests/cart.spec.ts -g "adds an item"` |
| Go | `scripts/tdd red T004 ./internal/cart -run 'TestAddItem$'` |
| pytest | `scripts/tdd red T004 tests/test_cart.py::test_adds_item` |
| cargo | `scripts/tdd red T004 -p cart adds_item` |

Script từ chối khi:

- code không biên dịch hoặc file test không nạp được: thêm hàm rỗng báo "not implemented" để test thất bại đúng lý do;
- test mới đã đạt ngay, hoặc không có test nào khớp tên;
- chạy `green` mà chưa từng `red` với cùng lệnh;
- test bị bỏ qua (skip).

Script không biết test thất bại có đúng lý do hay không. Người viết vẫn phải đọc thông báo lỗi.

### Sửa lỗi

```sh
scripts/tdd red   BUG-12 [@suite] <test>    # test tái hiện lỗi phải thất bại
scripts/tdd green BUG-12 [@suite] <test>    # đúng test đó phải đạt sau khi sửa
```

Dùng mã ticket (`PAY-42`) hoặc một tên ngắn (`BUG-empty-cart`). Không cần tính năng nào đang mở. Kết quả được ghi vào
`specs/bugs/<mã>.md`, và `gate` báo lỗi khi còn lỗi đã đỏ mà chưa xanh. Nếu bỏ không sửa nữa thì xoá file đó.

## CI

Trong CI, dùng `gate --no-feature`: Spec Kit lưu tính năng đang mở trong `.specify/feature.json`, file này không nằm trong git.
Với GitHub Actions, thêm các bước cài đặt của dự án bạn vào mẫu sau:

```yaml
name: Gate
on: [pull_request]
permissions:
  contents: read
jobs:
  gate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      # cài ngôn ngữ và thư viện của dự án ở đây
      - run: scripts/tdd gate --no-feature
```

Muốn kiểm tra cả nhật ký test của một tính năng, chỉ rõ thư mục: `SPECIFY_FEATURE_DIRECTORY=specs/001-cart scripts/tdd gate`.

## Nhắc nhở cho Claude Code

Agent được dặn viết test trước, nhưng không có gì ngăn nó viết code trước. `sdd-tdd init --hooks` thêm một hook vào
`.claude/settings.json` để nhắc khi nó sửa code mà không có test nào đang đỏ, mỗi vòng một lần. Hook không bao giờ chặn việc sửa,
vì viết hàm rỗng và refactor không cần test đỏ. `--no-hooks` để gỡ ra.

## Cấu hình: `.specify/tdd.json`

`sdd-tdd init` tự dò và tạo file này; sau đó file là của dự án, cứ sửa và commit.

```json
{
  "suites": {
    "unit": { "runner": "vitest", "command": "vitest run", "dir": "web" },
    "api": { "runner": "go", "command": "go test", "dir": "api", "all": ["./..."] },
    "e2e": { "runner": "playwright", "command": "playwright test", "dir": "web", "gate": false }
  },
  "gate": ["make lint", { "dir": "web", "run": "npm run lint" }],
  "setup": "docker compose up -d --wait; export DATABASE_URL=postgres://localhost/test",
  "skip_patterns": ["skipping: .* is not set"]
}
```

| Khoá | Ý nghĩa |
|---|---|
| `suites.*.runner` | `vitest`, `jest`, `playwright`, `node`, `go`, `cargo`, `pytest`, `junit` hoặc `exit` |
| `suites.*.command` | Lệnh chạy test, chưa có tên test. Tự tìm trong `node_modules/.bin` và `.venv/bin` |
| `suites.*.dir` | Thư mục chạy, mặc định là gốc dự án |
| `suites.*.all` | Tham số để chạy cả suite trong `gate` |
| `suites.*.gate` | `false` để `gate` bỏ qua suite này |
| `gate` | Lệnh phải đạt trước khi chạy test: linter, kiểm tra kiểu |
| `setup` | Đoạn bash chạy một lần ở đầu `gate`; biến được `export` có hiệu lực cho các bước sau. `red` và `green` không chạy nó |
| `skip_patterns` | Regex tìm trong output của test, cho những test tự bỏ qua mà vẫn báo đạt |

Framework khác: dùng `junit` nếu nó ghi được file JUnit XML, đặt `{report}` vào chỗ đường dẫn file, như
`"vendor/bin/phpunit --log-junit {report}"`. Không được thì dùng `exit`, chỉ dựa vào mã thoát. Khi đó script không phân biệt
được test thất bại với lỗi biên dịch hay gõ sai tên test.

## Luật riêng của dự án: `.specify/project/`

Đừng sửa các template và skill `speckit-*` đã cài: sửa rồi thì bản cập nhật không tới được chúng nữa. Hãy ghi những gì riêng của dự án
vào các file sau, file nào cũng tuỳ chọn, rồi chạy lại `sdd-tdd init` và commit:

| File trong `.specify/project/` | Được thêm vào |
|---|---|
| `commands/tasks.md`, `commands/implement.md`, `commands/converge.md` | Luật của bước đó, sau phần của `sdd-tdd` |
| `templates/spec.md`, `templates/plan.md`, `templates/tasks.md` | Cuối template đó, ví dụ một mục mà spec nào cũng phải điền |

Ví dụ: cách bật database để test, mỗi cấp test nằm ở đâu, mọi thao tác ghi phải tuân theo điều gì. Luật cho mọi loại việc thì để
trong `CLAUDE.md` / `AGENTS.md`, còn nguyên tắc thì để trong constitution.

## Chạy cả chuỗi từ terminal

Cần cài `sdd-tdd` trên máy: `uv tool install git+https://github.com/tyha2404/sdd-tdd`.

```sh
sdd-tdd specify workflow run sdd-tdd -i spec="Mô tả tính năng"
sdd-tdd specify workflow resume <run_id>     # tiếp tục sau khi dừng ở cổng duyệt hoặc bị lỗi
```

Cách này gọi `claude -p` cho từng bước và dừng ở ba cổng duyệt. `claude -p` không hỏi quyền được, nên hãy cho phép trước những
lệnh mà dự án cần, ví dụ:

```sh
export SPECKIT_INTEGRATION_CLAUDE_EXTRA_ARGS='--permission-mode acceptEdits --allowedTools "Bash(scripts/tdd *)" "Bash(.specify/scripts/*)"'
```

## Các file

| File | Của ai |
|---|---|
| `.specify/memory/constitution.md` | Dự án: nguyên tắc mọi tính năng phải theo. Sửa bằng `/speckit-constitution` |
| `.specify/tdd.json` | Dự án: suite test và gate |
| `.specify/project/` | Dự án: luật riêng cho các bước và template |
| `specs/NNN-ten/` | Dự án: đặc tả, kế hoạch, task và nhật ký TDD của một tính năng |
| `specs/bugs/` | Dự án: các lần chạy đỏ và xanh khi sửa lỗi |
| `scripts/tdd`, `docs/sdd-tdd.md`, phần còn lại của `.specify/`, skill `speckit-*` | `sdd-tdd` cài. Đừng sửa tay |

Cập nhật: chạy `uv tool upgrade sdd-tdd`, rồi `sdd-tdd init` trong dự án.
