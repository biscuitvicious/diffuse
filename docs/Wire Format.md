# diffuse — Wire Format Specification

This document specifies the JSON and JSON Lines (JSONL) wire format contracts implemented by the `diffuse` diff analysis engine. The wire format serves as the public serialized interface between the native Rust engine and consuming frontends, including the interactive terminal UI (`diffuse-tui`), the CLI `--json` and `--jsonl` output modes, and external tooling.

---

## 1. Design Principles & Architecture

The wire format is organized around three core architectural tenets:

1. **Zero Text Redundancy**: Traditional diff formats duplicate line text multiple times (pre-image text, post-image text, and intra-line subword slices). *diffuse* serializes text strictly within token runs (`OutputRun`). Complete pre- and post-image line contents are projected on demand via monoidal reconstruction (`runs_new_text` and `runs_old_text`):
   $$\text{new\_text}(R) = \sum_{r \in R,\; r.\text{kind} \notin \{\text{Del}, \text{MovedSrc}\}} r.\text{text}, \quad \text{old\_text}(R) = \sum_{r \in R,\; r.\text{kind} \notin \{\text{Add}, \text{MovedTgt}\}} r.\text{text}$$
2. **Compact Positional Token Batches**: Within every row, contiguous token runs sharing a `RunKind` are grouped into positional arrays (`[sign, [text, color?, sgr?], ...]`), eliminating repeated dictionary keys across high-frequency sub-line tokens.
3. **Uniform Object Record Framing**: All JSONL stream records (`file_header`, `hunk_header`, `row`, `file_footer`) are serialized as JSON objects discriminated by `"t"`. High-frequency `row` records use compact single-letter keys (`t`, `k`, `ol`, `nl`, `r`, `ms`, `ws`, `g`) and omit absent or default fields.

---

## 2. Streaming JSONL Protocol (`wire.jsonl`)

The streaming protocol emits a line-delimited sequence of JSON records. Each line is an independent, valid JSON object terminated by a newline (`\n`).

### 2.1 Stream Record Grammar

A valid JSONL stream conforms to the following state grammar per file diff:

$$\text{Stream} \to (\text{FileHeader} \cdot (\text{HunkHeader} \cdot \text{Row}^*)^* \cdot \text{FileFooter})^*$$

Every record contains a type discriminator field `"t"`:
- `"file_header"`: File-level diff metadata header.
- `"hunk_header"`: Hunk boundary coordinates and row count.
- `"row"`: Line-level token row (`OutputRow`).
- `"file_footer"`: File summary counts, syntax fences, and review notes.

```text
{"t":"file_header","path":"src/main.rs","status":"modified","newLineCount":3,"oldLineCount":3,"hunkCount":1}
{"t":"hunk_header","oldStart":1,"oldCount":3,"newStart":1,"newCount":3,"rowCount":3}
{"t":"row","k":"ctx","ol":1,"nl":1,"r":[[" ",["fn ","kw"],["main","fn"],["() {","pnc"]]]}
{"t":"row","k":"mod","ol":2,"nl":2,"r":[[" ",["    "]],["-",["old();"]],["+",["new","fn"],["();","pnc"]]]}
{"t":"row","k":"ctx","ol":3,"nl":3,"r":[[" ",["}","pnc"]]]}
{"t":"file_footer","path":"src/main.rs","counts":{"adds":0,"dels":0,"mods":1,"movs":0}}
```

---

## 3. Row Record Specification (`OutputRow`)

Every line within a diff hunk is serialized as a single-letter keyed JSON object:

$$\text{RowRecord} = \{\text{"t"}: \text{"row"}, \text{"k"}: \text{kind}, \dots\}$$

### 3.1 Keyed Dictionary Schema

| Key | Field | JSON Type | Description |
| :---: | :--- | :--- | :--- |
| **`t`** | `type` | `string` | Record discriminator, always `"row"`. |
| **`k`** | `kind` | `string` | Canonical emitted row classification: `"ctx"`, `"add"`, `"del"`, `"mod"`, `"mov"`, `"file"`. (`RowKind::Sep` is marked `skip_serializing` and is never emitted on the wire.) |
| **`ol`** | `old_line` *(optional)* | `integer` | 1-based coordinate in pre-image file. Omitted when absent (e.g. additions). |
| **`nl`** | `new_line` *(optional)* | `integer` | 1-based coordinate in post-image file. Omitted when absent (e.g. deletions). |
| **`r`** | `runs` *(optional)* | `array` | Sequence of batched diff runs (`[sign, ...syntax_runs]`). **Omitted for blank rows** where `runs` is empty. |
| **`ms`** | `mov_side` *(optional)* | `string` | Move side indicator: `"src"` (origin) or `"tgt"` (destination). Omitted when not a relocation row. |
| **`ws`** | `wholesale` *(optional)* | `boolean` | `true` when subword alignment was bypassed due to a wholesale rewrite. Omitted when `false`. |
| **`g`** | `group` *(optional)* | `object` | Peer reflow group identity: `{"id": <u32>, "slot": <usize>, "slots": <usize>, "n": <usize>, "m": <usize>}` (`"slots"` is omitted only when `0` in legacy snapshots). Omitted when not part of an N → M reflow group. |

### 3.2 Concrete Row Examples

1. **Context Row**:
   ```json
   {"t":"row","k":"ctx","ol":42,"nl":42,"r":[[" ",["fn ","kw"],["calculate","fn"],["() {","pnc"]]]}
   ```
2. **Blank Context Row** *(omits `"r"`)*:
   ```json
   {"t":"row","k":"ctx","ol":43,"nl":43}
   ```
3. **Deletion Row**:
   ```json
   {"t":"row","k":"del","ol":10,"r":[["-",["    let count = 0;"]]]}
   ```
4. **Addition Row**:
   ```json
   {"t":"row","k":"add","nl":15,"r":[["+",["    "],["let mut ","kw"],["count "],["= ","op"],["0","num"],[";","pnc"]]]}
   ```
5. **Modified Row with Subword Highlighting**:
   ```json
   {"t":"row","k":"mod","ol":25,"nl":27,"r":[[" ",["    "],["let ","kw"]],["-",["old_value"]],["+",["new_value","ty"]],[" ",[" = ","op"],["1","num"],[";","pnc"]]]}
   ```
6. **Relocated Block Destination**:
   ```json
   {"t":"row","k":"mov","nl":88,"ms":"tgt","r":[["+",["pub fn ","kw"],["helper","fn"],["() {}","pnc"]]]}
   ```
7. **Grouped Peer Row**:
   ```json
   {"t":"row","k":"add","nl":142,"r":[["+",["    additional_field"],[" : ","pnc"],["true","lit"],[",","pnc"]]],"g":{"id":7,"slot":2,"slots":3,"n":2,"m":3}}
   ```

---

## 4. Batched Token Run Specification (`OutputRun` & `Batch`)

Token runs are grouped into contiguous **batches** by diff classification (`RunKind`). Each batch is serialized as a variadic JSON array where the first element is the diff category sign, followed by one or more syntax runs:

$$[\text{sign}, \text{syntax\_run}_1, \text{syntax\_run}_2, \dots]$$

### 4.1 Diff Category Sign

The first element of every batch identifies the diff category for all contained syntax runs:

| Sign | Change Kind | Semantic Representation |
| :---: | :--- | :--- |
| `" "` | Context (`Ctx`) | Unchanged text present in both pre- and post-image. |
| `"-"` | Deletion (`Del`) | Text deleted from pre-image. |
| `"+"` | Addition (`Add`) | Text added in post-image. |
| `"<"` | Moved Source (`MovedSrc`) | Reflow-moved source text that left this line (old-side only; `is_del_like()`). |
| `">"` | Moved Target (`MovedTgt`) | Reflow-moved target text that entered this line (new-side only; `is_add_like()`). |

When deserializing signs, `"_"` is also accepted as an alias for `" "` (`Ctx`).

### 4.2 Syntax Run Representations

Individual syntax runs inside a batch carry text, syntax coloring, and optional SGR attributes without repeating the diff sign:

1. **Unstyled / Default Text** *(1-element array)*:
   $$[\text{"<text>"}]$$
   *Example*: `["    let x = "]` or `["old_fn();"]`
2. **Syntax Highlighted Run** *(2-element array)*:
   $$[\text{"<text>"}, \text{"<color>"}]$$
   *Example*: `["struct ", "kw"]` or `["Point", "ty"]`
3. **Syntax Highlighted with SGR Emphasis** *(3-element array)*:
   $$[\text{"<text>"}, \text{"<color>"} \mid \text{null}, \text{sgr}]$$
   *Example*: `["# Architecture", "dlm", 1]` (heading with SGR 1 bold)

### 4.3 Compression & Whitespace Absorption

During serialization, contiguous runs within each batch are automatically compacted:

1. **Style Coalescing**: Adjacent runs with identical `(color, sgr)` combine into a single text slice.
2. **Whitespace Absorption**: Per `TokenColor`, trailing whitespace folds into `kw`, `op`, `pnc`, and `ty` (e.g. `["let ", "kw"]`), and leading whitespace folds into `op` and `pnc` (e.g. `[" = ", "op"]`).
3. **Blank Rows**: Rows with no runs omit the `"r"` field entirely (`skip_serializing_if = "Option::is_none"`).

---

## 5. Canonical Semantic Color Abbreviations

The engine emits compact semantic color codes defined in [`crates/diffuse-syntax/src/color.rs`](../crates/diffuse-syntax/src/color.rs). Renderers map these identifiers to active terminal themes (`DiffuseTheme`). `TokenColor::Default` serializes as `null` (or is omitted in 1-element syntax runs).

| Code | Semantic Category | Typical Highlight Description |
| :---: | :--- | :--- |
| **`op`** | Syntax | Operators (`=`, `+`, `->`, `&&`, `\|\|`). |
| **`pnc`** | Syntax | Punctuation and structural delimiters (`;`, `,`, `::`, `()`, `{}`, `[]`). |
| **`att`** | Syntax | Attributes, annotations, decorators, and compiler directives (`#[test]`, `[[nodiscard]]`, `@Override`, `//go:build`). |
| **`kw`** | Syntax | Control flow, language keywords, and preprocessor directives (`fn`, `pub`, `match`, `#include`). |
| **`fn`** | Syntax | Function, method, and macro identifiers. |
| **`ty`** | Syntax | Type names, structs, traits, primitive types, and uppercase-initial named constants or enum variants (see note below). |
| **`str`** | Syntax | String literals. |
| **`chr`** | Syntax | Single-character literals (e.g. `'c'`, `'\n'`). |
| **`rgx`** | Syntax | Regular expression literals (e.g. `/[a-z]+/gi`). |
| **`num`** | Syntax | Numeric literals (integers, floats, hex values). |
| **`lit`** | Syntax | Literal values (`true`, `false`, `null`, `None`). |
| **`com`** | Syntax | Source comments and unstyled doc-comment prose. |
| **`bold`** | Markdown | Bold / strong emphasis text spans. |
| **`ita`** | Markdown | Italic / emphasized text spans. |
| **`stk`** | Markdown | Strikethrough text spans. |
| **`cde`** | Markdown | Inline code spans (distinct from strings for visual separation). |
| **`lnk`** | Markdown | Link anchor text spans. |
| **`url`** | Markdown | Link destination URL / target address. |
| **`rul`** | Markdown | Horizontal thematic divider rules (`---`, `***`). |
| **`dlm`** | Markdown | Delimiters, list bullets, heading hashes (`#`), blockquote bars (`>`). |
| **`tbd`** | Markdown | Markdown table grid borders and column dividers (`\|`). |
| **`thd`** | Markdown | Markdown table header cells. |
| **`lbd`** | Markdown | Markdown link formatting brackets (`[`, `]`, `(`, `)`). |
| **`qbd`** | Markdown | Markdown blockquote vertical indent bars. |
| **`fbd`** | Markdown | Fenced code block delimiters (```` ``` ````). |

### Unified `ty` Classification for Types and Named Constants

The wire contract intentionally omits a distinct token color for named constants. *diffuse* performs stateless, line-oriented lexical classification without a symbol table or type resolver; under language profiles with `types_by_case = true`, uppercase-initial identifiers are classified uniformly as `ty`, encompassing nominal types, enum variants, and named constants.

Distinguishing types from constants purely from lexical form is inherently ambiguous:

- Single-letter uppercase identifiers (`I`, `E`, `T`) serve both as mathematical or sentinel constants and as generic type parameters.
- All-caps acronyms (`EOF`, `PI`, `IO`, `URL`, `AST`) collide across constants, enum variants, module identifiers, and type names.
- Restricting a separate constant class to underscore-delimited `SCREAMING_SNAKE_CASE` would arbitrarily split closely related constants (for example, `PI` versus `MAX_PRECISION`), and declaration-site keywords (`const`, `static final`, `#define`) cannot propagate to use sites without semantic resolution.

Unifying uppercase-initial identifiers under `ty` preserves cross-language consistency and keeps the semantic palette deterministic.

---

## 6. Structural Framing Records

Structural framing records encapsulate file boundaries, metrics, syntax fences, and review notes.

### 6.1 `FileHeader` (`t = "file_header"`)

Emitted at the start of each file diff:

```json
{
  "t": "file_header",
  "path": "crates/diffuse-core/src/wire.rs",
  "status": "modified",
  "oldBytes": 38619,
  "newBytes": 41205,
  "newLineCount": 1109,
  "oldLineCount": 1050,
  "hunkCount": 2
}
```

- `path`: Target file path in post-image.
- `oldPath` *(optional)*: Source file path in pre-image; omitted when `None` (populated on renames).
- `oldMode` / `newMode` *(optional)*: File mode strings; omitted when `None`.
- `status`: Change status (`FileStatus`): `"added"`, `"deleted"`, `"modified"`, `"renamed"`, `"untracked"`, `"mode_changed"`, or `"unmodified"`.
- `isBinary` *(optional)*: `true` for binary files; omitted when `false`.
- `oldBytes` / `newBytes` *(optional)*: Byte sizes of old and new file snapshots; omitted when `None`.
- `oldLineCount` / `newLineCount`: Total line counts of old and new snapshots.
- `hunkCount`: Number of `hunk_header` records following for this file.

### 6.2 `HunkHeader` (`t = "hunk_header"`)

Emitted before the rows of each unified diff hunk:

```json
{
  "t": "hunk_header",
  "oldStart": 715,
  "oldCount": 25,
  "newStart": 715,
  "newCount": 90,
  "rowCount": 95
}
```

- `oldStart`, `oldCount`: Pre-image line coordinate range.
- `newStart`, `newCount`: Post-image line coordinate range.
- `rowCount`: Exact number of `"row"` records that follow under this hunk.
- `section` *(optional, deserialization)*: Optional section context string; `emit_file_jsonl` omits it, and `HunkHeader` omits it when empty.

### 6.3 `FileFooter` (`t = "file_footer"`)

Emitted upon completion of a file diff with summary counts, optional syntax fences, and optional attached review notes:

```json
{
  "t": "file_footer",
  "path": "crates/diffuse-core/src/wire.rs",
  "counts": {
    "adds": 75,
    "dels": 10,
    "mods": 5,
    "movs": 0,
    "notes": 2
  }
}
```

- `counts` (`FileCounts`): `adds`, `dels`, `mods`, `movs`, plus optional zero-omitted `notes`, `in_progress_notes`, and `resolved_notes` (snake_case).
- `fences` *(optional)*: Array of `OutputFence` objects (`{"start": <u32>, "end": <u32>, "lang": <string>}`); omitted when empty.
- `notes` *(optional)*: Array of `OutputNote` objects; omitted when empty. Each `OutputNote` contains:
  - `id`: Unique note identifier.
  - `file`: File path string.
  - `location` (`NoteLocation`): Tagged object with `"kind"`:
    - `{"kind": "file"}`
    - `{"kind": "line", "coord": {"oldLineNum"?: <u32>, "newLineNum"?: <u32>}}`
    - `{"kind": "range", "start": <DiffCoord>, "end": <DiffCoord>}`
  - `text`: Raw note body text.
  - `createdAt`: Creation timestamp (Unix epoch seconds).
  - `runs`: Batched token runs for the classified Markdown note body.
  - `contentHash` *(optional)*: Structural anchor hash (`LineHash`) for re-anchoring across reloads.
  - `status` *(optional)*: Note status (`"inProgress"` or `"resolved"`); omitted when `"open"`.
  - `originalSourceRows` *(optional)*: Captured `OutputRow` snapshots from note creation time; omitted when empty.

---

## 7. Full Tree Output Format (`--json`)

When invoked with `--json`, the engine emits the entire changeset as a single top-level `PipelineOutput` JSON object:

```json
{
  "branch": "main",
  "files": [
    {
      "path": "src/lib.rs",
      "status": "modified",
      "oldBytes": 1200,
      "newBytes": 1350,
      "newLineCount": 45,
      "oldLineCount": 40,
      "hunks": [
        {
          "oldStart": 1,
          "oldCount": 2,
          "newStart": 1,
          "newCount": 3,
          "rows": [
            {"t": "row", "k": "ctx", "ol": 1, "nl": 1, "r": [[" ", ["//! Crate docs", "com"]]]},
            {"t": "row", "k": "add", "nl": 2, "r": [["+", ["pub mod ", "kw"], ["wire"], [";", "pnc"]]]}
          ]
        }
      ],
      "counts": {
        "adds": 1,
        "dels": 0,
        "mods": 0,
        "movs": 0
      }
    }
  ]
}
```

- `branch` and `untrackedSkipped` are omitted when empty.
- Optional `OutputFile` fields (`oldPath`, `oldMode`, `newMode`, `isBinary`, `oldBytes`, `newBytes`, `fences`, `notes`) are omitted when `None`, `false`, or empty.
- Inside `OutputHunk.rows`, every row serializes using the exact same single-letter keyed object format (`{"t":"row","k":...}`) as in the streaming JSONL protocol.
