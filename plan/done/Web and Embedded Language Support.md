# Web and Embedded Language Support

## Roadmap & Status

- [x] **Step 1 (Action)** — [Single-file components (`.vue`, `.svelte`, `.astro`) and frontmatter](#step-1-action--single-file-components-vue-svelte-astro-and-frontmatter)
- [x] **Step 2 (Action)** — [SCSS and Less stylesheet profiles](#step-2-action--scss-and-less-stylesheet-profiles)
- [x] **Step 3 (Action)** — [Config and data key highlighting (YAML, TOML, JSON)](#step-3-action--config-and-data-key-highlighting-yaml-toml-json)
- [x] **Step 4 (Action)** — [JS/TS template literal interpolation and JSX/TSX markup](#step-4-action--jsts-template-literal-interpolation-and-jsxtsx-markup)
- [x] **Step 5 (Action)** — [HTML templates, PHP, GraphQL, and SQL profiles](#step-5-action--html-templates-php-graphql-and-sql-profiles)

## Executive Summary

This plan extends *diffuse*'s syntax classification and embedded-region pipeline across modern web component formats, stylesheet preprocessors, structured JSON, embedded expressions in JavaScript/TypeScript, and common web template and backend-adjacent languages.

HTML and XML/SVG already support multi-line `<style>` and `<script>` embedded regions via `FenceRegion`, single-line `<style>` / `<script>` spans, inline `style="..."` declarations, and standard DOM `on*` event handler attributes. The steps below reuse that existing region and classifier architecture rather than introducing separate ad-hoc pipelines:

1. **Zero pipeline duplication**: Multi-line embedded regions (`.vue` / `.svelte` `<script lang="ts">`, `.astro` and Markdown frontmatter, `<?php ... ?>`) flow through `fence_regions`, `block_comment_states`, and `for_each_line_classified_token_with_context`.
2. **Exact byte-for-byte text preservation**: Every inline delimiter, attribute quote, brace expression, and template block preserves exact input bytes (`sum(tok.text.len()) == line.len()`).
3. **Host boundary integrity**: Host-language boundaries (HTML/XML tags such as `<style>`, `<script>`, `</style>`, `</script>`) retain host markup highlighting rather than being dimmed as `TokenColor::FenceBorder`; non-tag fences (Markdown `` ``` `` and Astro `---`) retain `FenceBorder`.
4. **No golden regressions**: Every step preserves all existing golden corpora unless a deliberate visual improvement is reviewed and approved per [`tests/AGENTS.md`](../../tests/AGENTS.md).

---

## Step 1 (Action) — Single-file components (`.vue`, `.svelte`, `.astro`) and frontmatter

Extend the markup profile and `fence_regions` scanner to support Vue, Svelte, and Astro single-file components alongside YAML/TOML frontmatter in Markdown and TypeScript frontmatter in Astro.

### Affected files
- `crates/diffuse-syntax/src/language/markup.rs` — add `vue_profile()`, `svelte_profile()`, and `astro_profile()`.
- `crates/diffuse-syntax/src/profile/lang.rs` — add `LangProfile::is_markup(&self) -> bool` and route `has_multiline_lex_state` through it.
- `crates/diffuse-syntax/src/registry/map.rs` — register `vue`, `svelte`, and `astro` (`all_registered_profiles`: 16 → 19), add extensions to `REGISTERED_EXTENSIONS` and `lang_profile`, and map `vue`/`svelte`/`astro` and `scss`/`sass`/`less` in `fence_lang_ext`.
- `crates/diffuse-syntax/src/profile/comment.rs` — generalize markup state dispatch via `profile.is_markup()`; allow balanced `{...}` spans in `MarkupMultilineState::Tag` for `svelte` and `astro` so `>` inside arrow functions (e.g., `on:click={() => x > 1}`) does not terminate the opening tag.
- `crates/diffuse-syntax/src/fence.rs` — extend `embedded_markup_lang` to inspect `lang="..."` (exact ASCII case-insensitive match, avoiding `data-lang`) before falling back to `type="..."`; add leading `---` TypeScript frontmatter detection for `astro` and leading YAML (`---` with `:`) / TOML (`+++` with `=`) frontmatter detection for Markdown.
- `crates/diffuse-syntax/src/classifier/token.rs` — dispatch `profile.is_markup()` to `for_each_markup_token(text, profile.name, ...)`.
- `crates/diffuse-syntax/src/classifier/markup.rs` — add `MarkupFlavor` (`Standard`, `Vue`, `Svelte`, `Astro`):
  - **Astro**: emit standalone `---` frontmatter delimiters as `TokenColor::FenceBorder`; highlight `{...}` expressions in tags and template text via the TypeScript (`ts`) profile.
  - **Vue**: allow `@` and `#` attribute prefixes; classify quoted JS/TS directive values (`@*`, `v-on:*`, `:*`, `v-bind:*`, `v-if`, `v-else-if`, `v-show`, `v-for`, `v-model`, `v-model:*`, `v-text`, `v-html`) with the `ts` profile while preserving outer quotes as `TokenColor::String`; highlight `{{ ... }}` mustache interpolations with `Punctuation` delimiters and `ts` inner tokens.
  - **Svelte**: highlight `{...}` attribute and template expressions with `Punctuation` braces and `ts` inner tokens; highlight template block heads (`#if`, `:else`, `:else if`, `/if`, `#each`, `/each`, `#await`, `:then`, `:catch`, `/await`, `#key`, `/key`, `#snippet`, `/snippet`, `@html`, `@const`, `@debug`, `@render`) as `TokenColor::Keyword`.

---

## Step 2 (Action) — SCSS and Less stylesheet profiles

Extend CSS classification to support `.scss` and `.less` stylesheets (and `<style lang="scss">` / `<style lang="less">` embedded regions in Vue and Svelte):

- Register `scss` and `less` profiles (or parameterized CSS variants) in `crates/diffuse-syntax/src/language/css.rs` and `crates/diffuse-syntax/src/registry/map.rs`.
- Enable `//` line comments in addition to `/* ... */` block comments.
- Classify `$variable` (SCSS) and `@variable` (Less) bindings and references as `TokenColor::Type` (matching CSS `--custom-property` conventions).
- Classify `&` parent selectors as `TokenColor::Keyword` or `TokenColor::Operator`, and preprocessor at-rules (`@use`, `@forward`, `@mixin`, `@include`, `@extend`, `@function`, `@return`, `@if`, `@else`, `@each`, `@for`, `@while`) as `TokenColor::Keyword`.
- Point `embedded_markup_lang` in `fence.rs` and `fence_lang_ext` in `registry/map.rs` to `"scss"` / `"less"` once registered.

---

## Step 3 (Action) — Config and data key highlighting (YAML, TOML, JSON)

Distinguish property keys and structural headers across YAML, TOML, and JSON (both standalone files and embedded frontmatter / `<script>` blocks), using `TokenColor::Attribute` for keys to match HTML and CSS conventions:

- **YAML**: classify mapping keys before `:` (including sequence-item keys after `- `) as `TokenColor::Attribute`; classify anchors (`&name`) and aliases (`*name`) as `TokenColor::Type`.
- **TOML**: classify keys before `=` (including dotted and quoted keys) as `TokenColor::Attribute`; classify `[section]` and `[[array.table]]` headers as `TokenColor::Type`.
- **JSON**: classify quoted object keys immediately followed by optional whitespace and `:` as `TokenColor::Attribute` instead of `TokenColor::String`, leaving string values, array elements, and malformed/unclosed strings as `TokenColor::String`.
- Audit affected golden corpora containing `.toml`, `.yml`/`.yaml`, and `.json` files (including embedded JSON blocks in `web/solstice-{2,3,4}`) before accepting the visual change.

---

## Step 4 (Action) — JS/TS template literal interpolation and JSX/TSX markup

Improve embedded expression readability inside JavaScript and TypeScript:

1. **Template literal interpolation**: Inside backtick template literals (`` `telemetry: ${station.id}` ``), emit the surrounding literal segments and backticks as `TokenColor::String`, `${` and `}` as `TokenColor::Punctuation`, and inner expressions via recursive JS/TS classification (tracking nested braces and strings).
2. **JSX/TSX markup**: Add a dedicated `jsx`/`tsx` flavor or profile layer so angle-bracket element tags inside JS/TS expressions (`<Button className="primary" onClick={save}>`) highlight tag names as `Keyword`, attributes as `Attribute`, quoted strings as `String`, and `{...}` props/children as embedded JS/TS without misclassifying `<` and `>` as relational operators.

---

## Step 5 (Action) — HTML templates, PHP, GraphQL, and SQL profiles

Add standalone and hybrid profiles for common template and backend-adjacent web languages:

- **HTML templates**: Jinja2 / Django / Nunjucks / Twig (`{% ... %}`, `{{ ... }}`, `{# ... #}`), Handlebars/Mustache, and Go `html/template`.
- **PHP (`.php`)**: Markup host with embedded `<?php ... ?>` / `<?= ... ?>` regions routed through the existing `FenceRegion` pipeline.
- **GraphQL (`.graphql`, `.gql`)**: Schema and query keywords, type names, directives (`@deprecated`), comments (`#`), and string/numeric literals.
- **SQL (`.sql`)**: Case-insensitive DDL/DML keywords, `--` and `/* ... */` comments, single-quoted strings with `''` escaping, double-quoted identifiers, and numeric literals.
