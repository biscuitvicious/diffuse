# JVM, .NET, and Tier 1 Language Support

## Roadmap & Status

- [x] **Step 1 (Action)** — [Java profile (`.java`) and Gradle `calcus` benchmark](#step-1-action--java-profile-java-and-gradle-calcus-benchmark)
- [x] **Step 2 (Action)** — [Kotlin profile (`.kt`, `.kts`) and Gradle Kotlin DSL `calcus` benchmark](#step-2-action--kotlin-profile-kt-kts-and-gradle-kotlin-dsl-calcus-benchmark)
- [ ] **Step 3 (Action)** — [C# profile (`.cs`) and .NET SDK `calcus` benchmark](#step-3-action--c-profile-cs-and-net-sdk-calcus-benchmark)
- [ ] **Step 4 (Action)** — [ASP.NET Core Razor profile (`.cshtml`, `.razor`) and `web/solstice/razor` benchmark](#step-4-action--aspnet-core-razor-profile-cshtml-razor-and-websolsticerazor-benchmark)
- [ ] **Step 5 (Action)** — [F# profile (`.fs`, `.fsi`, `.fsx`) and .NET SDK `calcus` benchmark](#step-5-action--f-profile-fs-fsi-fsx-and-net-sdk-calcus-benchmark)
- [ ] **Step 6 (Action)** — [Ruby profile (`.rb`, `Gemfile`, `Rakefile`) and Rake/Bundler `calcus` benchmark](#step-6-action--ruby-profile-rb-gemfile-rakefile-and-rakebundler-calcus-benchmark)
- [ ] **Step 7 (Action)** — [Swift profile (`.swift`) and SwiftPM `calcus` benchmark](#step-7-action--swift-profile-swift-and-swiftpm-calcus-benchmark)
- [ ] **Step 8 (Action)** — [Protobuf profile (`.proto`) and `data/proto` benchmark](#step-8-action--protobuf-profile-proto-and-dataproto-benchmark)
- [ ] **Step 9 (Action)** — [Dockerfile and Terraform/HCL profiles (`.tf`, `.tfvars`, `.hcl`) and `infra/` benchmarks](#step-9-action--dockerfile-and-terraformhcl-profiles-tf-tfvars-hcl-and-infra-benchmarks)

## Executive Summary

This plan expands `diffuse-syntax` from **29 to 39 language profiles** covering the JVM ecosystem (Java, Kotlin), the .NET ecosystem (C#, ASP.NET Core Razor, F#), and widely encountered Tier 1 languages (Ruby, Swift, Protocol Buffers, Dockerfile, and Terraform/HCL). Notably, it splits `.java` out of its current C-profile alias so Java files receive dedicated keyword, annotation, text-block, and Javadoc classification.

Every new profile is paired with a real, host-verified benchmark project in `tests/lang` using each ecosystem's canonical build tool and test runner, with harvested golden corpora in `tests/golden`. No third-party runtime math libraries are permitted in `calcus` implementations; canonical build tools and standard test harnesses only.

### Host Toolchain and Canonical Build Matrix (Rocky Linux 10.3)

All toolchains below were verified available via `dnf` on the current host (none are pre-installed yet):

| Step | Language | Host Package / Toolchain | Canonical Build Tool | `tests/lang` Benchmark |
| :--- | :--- | :--- | :--- | :--- |
| 1 | Java 25 LTS (`.java`) | `java-25-openjdk-devel` (AppStream) | Gradle (`./gradlew` wrapper; `build.gradle.kts`) | `calcus/java/` (5 stages) |
| 2 | Kotlin (`.kt`, `.kts`) | `java-25-openjdk-devel` (JVM) | Gradle Kotlin DSL (`build.gradle.kts`, `settings.gradle.kts`) | `calcus/kotlin/` (5 stages) |
| 3 | C# 14 (`.cs`) | `dotnet-sdk-10.0` (AppStream) | .NET SDK (`.csproj`, `dotnet build` / `dotnet test`) | `calcus/csharp/` (5 stages) |
| 4 | Razor (`.cshtml`, `.razor`) | `dotnet-sdk-10.0` (AppStream) | .NET SDK (`Microsoft.NET.Sdk.Web` `.csproj`) | `web/solstice/razor/` (3 stages) |
| 5 | F# 10 (`.fs`, `.fsi`, `.fsx`) | `dotnet-sdk-10.0` (AppStream) | .NET SDK (`.fsproj`, `dotnet build` / `dotnet test`) | `calcus/fsharp/` (5 stages) |
| 6 | Ruby 3.3 (`.rb`, `Gemfile`, `Rakefile`) | `ruby`, `rubygem-bundler`, `rubygem-rake`, `rubygem-minitest` (AppStream) | Bundler + Rake (`Gemfile`, `Rakefile`, Minitest) | `calcus/ruby/` (5 stages) |
| 7 | Swift 6.3.2 (`.swift`) | `swift-lang` (EPEL 10 — native Linux toolchain) | Swift Package Manager (`Package.swift`, `swift build` / `swift test`) | `calcus/swift/` (5 stages) |
| 8 | Protobuf (`.proto`) | `protobuf-compiler` 3.19.6 (Rocky CRB) | `protoc` | `data/proto/` (3 stages) |
| 9 | Dockerfile & HCL (`.tf`, `.tfvars`, `.hcl`) | `podman` 6.1.4 (AppStream), `opentofu` 1.13.11 (EPEL 10) | `podman build` / `tofu fmt -check` & `tofu validate` | `infra/docker/` & `infra/terraform/` (3 stages each) |

### Architectural Invariants

1. **Exact byte-for-byte text preservation**: Every classifier must preserve input bytes verbatim (`sum(tok.text.len()) == line.len()`).
2. **Shared multi-line and embedded-region pipeline**: Multi-line comments, raw strings, text blocks, and hybrid template regions (Razor delegating C# spans) flow through `BlockCommentState`, `FenceRegion`, and `MarkupFlavor` rather than introducing parallel rendering pipelines.
3. **Existing corpus integrity**: None of the 62 existing golden corpora may regress; any intentional change (for example, any existing `.java` fixture split out of the C profile) must be explicitly inspected and approved before committing per [`tests/AGENTS.md`](../tests/AGENTS.md).
4. **Test-first verification and review pauses**: Each Action step adds failing unit tests before implementing classifier changes, harvests representative golden stages, passes `scripts/check.sh` cleanly, and pauses for visual review before committing or pushing.

---

## Step 1 (Action) — Java profile (`.java`) and Gradle `calcus` benchmark

Split `.java` out of its current C-profile alias in [`crates/diffuse-syntax/src/registry/map.rs`](../crates/diffuse-syntax/src/registry/map.rs) and introduce a dedicated Java profile.

### Toolchain and project layout
- Install `java-25-openjdk-devel` via `dnf` (and bootstrap Gradle wrapper `./gradlew` with the official Gradle distribution, using `build.gradle.kts` / `settings.gradle.kts` — note Gradle remains the canonical JVM build tool for new Java/Kotlin projects).
- Build `tests/lang/calcus/java/` across 5 stages conforming to `calcus/SPEC.md` and `run_acceptance.py --stage <N>`:
  - Stage 1: single-class addition/subtraction baseline (`App.java`, JUnit tests).
  - Stage 2: recursive-descent precedence, parentheses, `%`, span-bearing diagnostics.
  - Stage 3: AST (`sealed interface Expr` + `record` nodes), right-associative `^`, constants, math builtins.
  - Stage 4: `record Complex(double re, double im)`, Smith division, imaginary literals, branch cuts.
  - Stage 5: trigonometry, CLI flags, RFC 8259 `--json`, multi-class package split (`src/main/java/calcus/*.java`).
- Harvest stages 3–5 (and 1–2 if desired for text-block/annotation coverage) into `tests/golden/calcus/java-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/java.rs`, registered in `registry/map.rs` (profiles: 29 → 30; re-route `"java"` from `c` to `java`).
- Keywords (including modern Java: `record`, `sealed`, `non-sealed`, `permits`, `var`, `yield`, `module`, `requires`, `exports`), literals (`true`, `false`, `null`), primitive types (`boolean`, `byte`, `char`, `double`, `float`, `int`, `long`, `short`, `void`).
- `@Annotation(...)` heads highlighted as `Attribute` with arguments tokenized normally (matching the PHP 8 attribute pattern).
- Multi-line `"""..."""` text blocks tracked via `BlockCommentState`.
- Javadoc `/** ... */` routed through the existing `@tag` / param / type doc-block pipeline.
- Numeric literals with `_` separators, `0x`/`0b`, float suffixes (`f`/`F`/`d`/`D`/`l`/`L`), and scientific notation.
- Check whether any existing golden corpus contains `.java` files before regenerating goldens.

---

## Step 2 (Action) — Kotlin profile (`.kt`, `.kts`) and Gradle Kotlin DSL `calcus` benchmark

Add Kotlin support, exercising both application source files (`.kt`) and real Gradle Kotlin DSL scripts (`build.gradle.kts`, `settings.gradle.kts`).

### Toolchain and project layout
- Reuses `java-25-openjdk-devel` and Gradle from Step 1.
- Build `tests/lang/calcus/kotlin/` across 5 stages with `build.gradle.kts` / `settings.gradle.kts`, Kotlin stdlib only, and JUnit / `kotlin.test` verification.
- Harvest stages 3–5 into `tests/golden/calcus/kotlin-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/kotlin.rs`, registered for `.kt` and `.kts` (profiles: 30 → 31).
- Keywords (`fun`, `val`, `var`, `data`, `sealed`, `object`, `companion`, `suspend`, `inline`, `reified`, `crossinline`, `noinline`, `when`, `is`, `in`, `as`, `by`, `where`, `override`, `lateinit`, `typealias`, `package`, `import`), literals (`true`, `false`, `null`).
- Builtin types (`Any`, `Boolean`, `Byte`, `Char`, `Double`, `Float`, `Int`, `Long`, `Nothing`, `Short`, `String`, `Unit`, `Array`, `List`, `Map`, `Set`).
- `@Annotation` (including use-site targets like `@get:JvmName`), nested `/* ... */` block comments (matching Rust nesting), KDoc `/** ... */` tags.
- Triple-quoted raw strings `"""..."""` with multi-line state tracking.
- String interpolation `$var` and `${expr}` (splitting `$` / `${` / `}` as `Punctuation` and classifying inner expressions recursively, reusing the JS/TS template-literal pattern).
- Operators (`?.`, `?:`, `!!`, `::`, `->`, `..`, `..<`, `===`, `!==`).

---

## Step 3 (Action) — C# profile (`.cs`) and .NET SDK `calcus` benchmark

Add C# support backed by the native Linux .NET 10 LTS SDK.

### Toolchain and project layout
- Install `dotnet-sdk-10.0` via `dnf`.
- Build `tests/lang/calcus/csharp/` across 5 stages using SDK-style `.csproj` (`dotnet build`, `dotnet test` with xUnit or MSTest, or a zero-dependency unit test runner if offline restore is preferred). Note: MSBuild `.csproj` and `.fsproj` files are already handled by the existing `xml` profile; register `.csproj`/`.fsproj`/`.props`/`.targets` extensions under `"xml"` in `registry/map.rs` if not already mapped.
- Harvest stages 3–5 into `tests/golden/calcus/csharp-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/csharp.rs`, registered for `.cs` (profiles: 31 → 32).
- Keywords (including `record`, `struct`, `interface`, `namespace`, `using`, `async`, `await`, `readonly`, `required`, `init`, `get`, `set`, `var`, `dynamic`, `sealed`, `abstract`, `virtual`, `override`, `partial`, `switch`, `when`, `match` patterns, and LINQ contextual keywords `from`/`where`/`select`/`orderby`/`group`/`join`/`let`).
- Builtin types (`bool`, `byte`, `sbyte`, `char`, `decimal`, `double`, `float`, `int`, `uint`, `nint`, `nuint`, `long`, `ulong`, `short`, `ushort`, `object`, `string`, `void`).
- `[Attribute(...)]` structured heads (preserving arguments as normal tokens), preprocessor directives (`#if`, `#else`, `#endif`, `#region`, `#endregion`, `#nullable`, `#pragma`), `///` XML doc comments.
- Verbatim strings `@"..."` (`""` escape), raw string literals `"""..."""`, and interpolated strings `$"...{expr}..."` / `$@"..."` / `$"""..."""` (recursive brace classification).
- Operators (`??`, `??=`, `?.`, `?[]`, `=>`, `::`, `==`, `!=`, `<=`, `>=`).

---

## Step 4 (Action) — ASP.NET Core Razor profile (`.cshtml`, `.razor`) and `web/solstice/razor` benchmark

Add hybrid ASP.NET Core Razor markup support delegating embedded C# regions straight to Step 3's C# classifier.

### Toolchain and project layout
- Reuses `dotnet-sdk-10.0` from Step 3.
- Build `tests/lang/web/solstice/razor/` across 3 stages using `Microsoft.NET.Sdk.Web` `.csproj` (`dotnet build` verification), covering `@page`, `@model`, `@inject`, `@using`, `@* ... *@` comments, `@{ ... }` / `@code { ... }` blocks, `@if`/`@foreach`/`@switch`, inline `@Model.Prop` / `@(expr)`, tag attributes, and embedded `<style>`/`<script>` blocks.
- Harvest stages 2–3 into `tests/golden/web/solstice-razor-{2,3}`.

### Profile and classifier scope
- Extend `language/markup.rs`, `profile/lang.rs` (`is_markup()`), `profile/comment.rs` (`MarkupMultilineState::RazorComment` for `@* ... *@`, plus multi-line C# block tracking via `FenceRegion`), `registry/map.rs` (profiles: 32 → 33; `.cshtml`, `.razor`), and `classifier/markup.rs` (`MarkupFlavor::Razor`).
- New helper `crates/diffuse-syntax/src/classifier/razor.rs` dispatching `@code { ... }`, `@{ ... }`, `@functions { ... }`, `@if`/`@foreach`/`@for`/`@while`/`@switch`/`@section`, `@(...)` explicit expressions, and `@ident.Member` implicit expressions to the C# classifier while highlighting directives (`@page`, `@model`, `@using`, `@inject`, `@layout`, `@attribute`, `@typeparam`) as `Keyword` or `Attribute`.

---

## Step 5 (Action) — F# profile (`.fs`, `.fsi`, `.fsx`) and .NET SDK `calcus` benchmark

Add F# support completing the .NET suite and exercising ML-family syntax.

### Toolchain and project layout
- Reuses `dotnet-sdk-10.0` from Step 3.
- Build `tests/lang/calcus/fsharp/` across 5 stages with SDK-style `.fsproj` (`dotnet build` / `dotnet test`), progressing from flat expressions through discriminated unions (`type Expr = ...`), pattern matching, `Complex` module with operator overloads, and multi-file module decomposition (`.fs` compilation order in `.fsproj`).
- Harvest stages 3–5 into `tests/golden/calcus/fsharp-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/fsharp.rs`, registered for `.fs`, `.fsi`, `.fsx` (profiles: 33 → 34).
- Significant-indentation profile (`significant_indent: true`).
- Keywords (`let`, `rec`, `mutable`, `use`, `do`, `fun`, `function`, `match`, `with`, `when`, `if`, `then`, `elif`, `else`, `for`, `to`, `downto`, `in`, `while`, `try`, `finally`, `raise`, `type`, `module`, `namespace`, `open`, `member`, `static`, `override`, `abstract`, `interface`, `inherit`, `new`, `async`, `task`, `return`, `yield`, `and`, `or`, `not`, `of`, `as`, `lazy`, `inline`), literals (`true`, `false`, `null`).
- Operators (`|>`, `<|`, `>>`, `<<`, `->`, `<-`, `::`, `@`, `=`, `<>`, `<=`, `>=`, `&&`, `||`).
- Nested `(* ... *)` block comments alongside `//` line comments and `///` XML doc comments.
- `[<Attribute>]` heads, verbatim `@"..."`, triple-quoted `"""..."""`, and interpolated `$"...{expr}..."` strings.
- Care with single quotes: distinguish char literals (`'a'`, `'\n'`) from ML type variables (`'a`, `'T`) and identifier primes (`x'`).

---

## Step 6 (Action) — Ruby profile (`.rb`, `Gemfile`, `Rakefile`) and Rake/Bundler `calcus` benchmark

Add Ruby support with Bundler/Rake project conventions and file-pattern rules for extensionless Ruby build files.

### Toolchain and project layout
- Install `ruby`, `rubygem-bundler`, `rubygem-rake`, and `rubygem-minitest` via `dnf`.
- Build `tests/lang/calcus/ruby/` across 5 stages with `Gemfile`, `Rakefile`, `bin/calcus`, `lib/calcus/*.rb`, and `test/calcus_test.rb` (`bundle exec rake test` or `rake test` using system gems).
- Harvest stages 3–5 into `tests/golden/calcus/ruby-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/ruby.rs`, registered for `.rb`, `.rake`, `.gemspec`, plus `FILE_PATTERN_RULES` for `Gemfile`, `Rakefile`, `Guardfile`, `Berksfile`, `Vagrantfile`, and `Capfile` (profiles: 34 → 35).
- Keywords (`def`, `end`, `class`, `module`, `if`, `elsif`, `else`, `unless`, `case`, `when`, `in`, `while`, `until`, `for`, `do`, `begin`, `rescue`, `ensure`, `retry`, `return`, `yield`, `break`, `next`, `redo`, `defined?`, `alias`, `super`, `self`, `and`, `or`, `not`, `then`), literals (`true`, `false`, `nil`, `__FILE__`, `__LINE__`, `__dir__`).
- Symbols (`:name`, `:"quoted"`), instance/class/global variables (`@x`, `@@x`, `$x` splitting sigil as `Punctuation` and name as `Default`), method definitions (`def name` including `?`/`!`/`=` suffixes).
- String interpolation `#{expr}` inside double-quoted strings, heredocs (`<<~EOF`, `<<-EOF`, `<<'EOF'`), `/regex/` literals (reusing `slash_regex` disambiguation), `%w[...]`/`%i[...]`/`%r{...}` quote-like literals, and `=begin ... =end` multi-line block comments.

---

## Step 7 (Action) — Swift profile (`.swift`) and SwiftPM `calcus` benchmark

Add Swift support backed by the native Linux Swift 6.3.2 toolchain in EPEL 10 (Swift is actively maintained on Linux via `swift-lang` and SwiftPM).

### Toolchain and project layout
- Install `swift-lang` via `dnf` (EPEL 10).
- Build `tests/lang/calcus/swift/` across 5 stages with Swift Package Manager (`Package.swift`, `Sources/Calcus/*.swift`, `Tests/CalcusTests/*.swift`, `swift build` / `swift test` using XCTest or Swift Testing). Note: `Package.swift` itself exercises Swift manifest syntax.
- Harvest stages 3–5 into `tests/golden/calcus/swift-*`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/swift.rs`, registered for `.swift` (profiles: 35 → 36).
- Keywords (`func`, `let`, `var`, `struct`, `class`, `enum`, `protocol`, `actor`, `extension`, `import`, `typealias`, `associatedtype`, `init`, `deinit`, `subscript`, `get`, `set`, `willSet`, `didSet`, `if`, `else`, `guard`, `switch`, `case`, `default`, `where`, `for`, `in`, `while`, `repeat`, `break`, `continue`, `fallthrough`, `return`, `throw`, `throws`, `rethrows`, `try`, `catch`, `defer`, `do`, `async`, `await`, `some`, `any`, `inout`, `mutating`, `static`, `private`, `fileprivate`, `internal`, `package`, `public`, `open`, `final`, `override`, `self`, `Self`, `super`), literals (`true`, `false`, `nil`).
- Builtin types (`Bool`, `Character`, `Double`, `Float`, `Int`, `Int8`, `Int16`, `Int32`, `Int64`, `String`, `UInt`, `Void`, `Array`, `Dictionary`, `Optional`, `Result`, `Set`).
- `@attribute` / `@propertyWrapper` heads, nested `/* ... */` block comments, `///` doc comments (Markdown).
- Multi-line `"""..."""` strings, extended raw delimiters `#"..."#`, and `\(expr)` string interpolation with balanced-paren recursion.

---

## Step 8 (Action) — Protobuf profile (`.proto`) and `data/proto` benchmark

Add Protocol Buffers (proto3 / Editions) support.

### Toolchain and project layout
- Install `protobuf-compiler` via `dnf --enablerepo=crb install -y protobuf-compiler` (Rocky CRB).
- Build `tests/lang/data/proto/` across 3 stages (`observatory/v1/station.proto`, `observatory/v1/telemetry.proto`, `Makefile` invoking `protoc --descriptor_set_out=/dev/null`), covering progressive schema evolution, `oneof`, `map<K, V>`, `reserved`, custom options, streaming gRPC `service`/`rpc`, and doc comments.
- Harvest stages 2–3 into `tests/golden/data/proto-{2,3}`.

### Profile and classifier scope
- New module `crates/diffuse-syntax/src/language/proto.rs`, registered for `.proto` (profiles: 36 → 37).
- Keywords (`syntax`, `edition`, `package`, `import`, `weak`, `public`, `option`, `message`, `enum`, `service`, `rpc`, `returns`, `stream`, `oneof`, `map`, `repeated`, `optional`, `required`, `reserved`, `extensions`, `extend`, `to`, `max`), literals (`true`, `false`).
- Builtin scalar types (`bool`, `bytes`, `double`, `fixed32`, `fixed64`, `float`, `int32`, `int64`, `sfixed32`, `sfixed64`, `sint32`, `sint64`, `string`, `uint32`, `uint64`).
- `//` and `/* ... */` comments, double/single-quoted strings, numeric field tags and hex/float literals, `service`/`rpc` names as `Function`, message/enum names as `Type`, and option names such as `[deprecated = true]` as `Attribute`.

---

## Step 9 (Action) — Dockerfile and Terraform/HCL profiles (`.tf`, `.tfvars`, `.hcl`) and `infra/` benchmarks

Add Dockerfile and Terraform/HCL profiles to round out everyday repository infrastructure diffs.

### Toolchain and project layout
- Install `podman` (AppStream) and `opentofu` (EPEL 10) via `dnf`.
- Build two 3-stage benchmarks under `tests/lang/infra/`:
  - `infra/docker/` (`Dockerfile`, `Dockerfile.dev`, `Makefile` verifying syntax/parse via `podman build --no-cache` or dry-run validation where appropriate without requiring large external pulls if offline).
  - `infra/terraform/` (`versions.tf`, `variables.tf`, `main.tf`, `outputs.tf`, `terraform.tfvars`, `Makefile` running `tofu fmt -check` and `tofu validate` with no remote backend credentials).
- Harvest stages 2–3 of each into `tests/golden/infra/docker-{2,3}` and `tests/golden/infra/terraform-{2,3}`.

### Profile and classifier scope
- **Dockerfile** (`crates/diffuse-syntax/src/language/dockerfile.rs`, profiles: 37 → 38):
  - `FILE_PATTERN_RULES` for `Dockerfile`, `Containerfile`, `Dockerfile.*`, `Containerfile.*`, `*.dockerfile`, `*.containerfile`.
  - Case-insensitive leading instruction keywords (`FROM`, `AS`, `RUN`, `CMD`, `LABEL`, `EXPOSE`, `ENV`, `ADD`, `COPY`, `ENTRYPOINT`, `VOLUME`, `USER`, `WORKDIR`, `ARG`, `ONBUILD`, `STOPSIGNAL`, `HEALTHCHECK`, `SHELL`), `#` comments (excluding `# syntax=` parser directive styled as `Attribute`/`Keyword`), `--flag=value` options as `Attribute`, `${VAR}` interpolation, JSON exec-form arrays, and shell-form command highlighting on `RUN`/`CMD`/`ENTRYPOINT` lines (including backslash line continuations).
- **Terraform / HCL** (`crates/diffuse-syntax/src/language/hcl.rs`, profiles: 38 → 39):
  - Registered for `.tf`, `.tfvars`, `.hcl`, `.tofu`, `.tofutest.hcl`.
  - Block keywords (`terraform`, `provider`, `resource`, `data`, `variable`, `output`, `locals`, `module`, `dynamic`, `content`, `for_each`, `lifecycle`, `moved`, `import`, `check`, `assert`, `required_providers`, `backend`), control expressions (`for`, `in`, `if`), literals (`true`, `false`, `null`).
  - Attribute keys before `=` as `Attribute` (matching YAML/TOML/JSON conventions), `#`, `//`, and `/* ... */` comments, heredocs (`<<EOF`, `<<-EOF`), `${expr}` string interpolation, and builtin function calls as `Function`.

---

## Release Readiness Checklist (Post-Step 9)

Once all 9 Action steps are reviewed, committed, and pushed:

1. Verify `all_registered_profiles()` covers all 39 profiles with 100% extension/pattern registration tests.
2. Verify full workspace verification (`./scripts/check.sh`) and confirm zero unintended golden drift across all corpora.
3. Archive this plan under `plan/done/JVM, .NET, and Tier 1 Language Support.md` before cutting the release.
