//! Command routing and execution dispatch across TUI, pager, markdown, direct
//! path diffing, and streaming diff modes.

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
    process,
    sync::mpsc::Receiver,
};

use diffuse::{
    core::{
        GitCompare, NotesScope, ReviewSpec, ReviewSubject, validate_disk_pathspecs,
        validate_git_pathspecs,
    },
    git::{Repository, diff_paths_with_pathspecs, is_inside_work_tree},
    notes::resolve_notes_location,
    prelude::*,
    render::{
        Badge, GutterSide, MarkdownFileSummary, render_file_diff_projected, render_file_markdown,
        render_file_structure, render_markdown_summary, render_raw_file_diff_with_width,
        summarize_file_markdown,
    },
    streaming::{
        self, GitRepoMeta, StreamParseOutcome, spawn_git_compare_stream_pipeline,
        spawn_git_compare_stream_pipeline_mapped, stream_diff_reader_batch_mapped_with_paths,
        stream_diff_reader_with_paths, stream_parsed_files, stream_parsed_files_mapped,
    },
    theme::discard_pending_terminal_input,
    tui::StreamMeta,
    wire::emit_file_jsonl,
};

use super::{
    args::{Args, SubCommand},
    theme::{ThemeTarget, init_color_mode, resolve_theme, resolve_tui_theme},
};
use crate::{logs_cli, notes_cli};

/// Surface a refused corrupt diff or unmatched positive pathspecs discovered
/// while streaming a patch file or stdin diff.
///
/// Files parsed before any error still render, then diagnostics are reported on
/// `stderr` and the process exits with code `2` when corrupt hunks or unmatched
/// pathspecs occurred.
fn check_stream_parse_outcome(outcome: Receiver<StreamParseOutcome>) {
    let Ok(outcome) = outcome.recv() else {
        return;
    };
    let mut had_error = false;
    if let Err(e) = outcome.parse_result {
        eprintln!("diffuse: corrupt diff: {e}");
        had_error = true;
    }
    for missing in &outcome.unmatched_pathspecs {
        eprintln!(
            "diffuse: warning: pathspec '{}' did not match any file(s)",
            missing.to_string_lossy()
        );
        had_error = true;
    }
    if had_error {
        process::exit(2);
    }
}

fn report_missing_pathspecs_and_exit(missing: &[OsString]) -> ! {
    for ps in missing {
        eprintln!(
            "diffuse: pathspec '{}' did not match any file(s)",
            ps.to_string_lossy()
        );
    }
    process::exit(2);
}

/// Decide whether an invocation routes to non-interactive diff stream parsing
/// (`true`) or to the git review/direct reviewer (`false`).
pub fn route_mode(
    diff_opt: Option<&Path>,
    git_revs: &[OsString],
    stdin_tty: bool,
    has_piped_stdin: bool,
) -> bool {
    if diff_opt.is_some() {
        return true;
    }
    if !git_revs.is_empty() || stdin_tty {
        return false;
    }
    has_piped_stdin
}

/// Returns true if an interactive terminal session can be driven via stdin or
/// the controlling terminal (`/dev/tty`).
pub fn is_terminal_interactive(stdin_tty: bool) -> bool {
    #[cfg(unix)]
    {
        stdin_tty
            || fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .is_ok()
    }
    #[cfg(not(unix))]
    {
        stdin_tty
    }
}

pub fn dispatch(args: &Args) -> io::Result<()> {
    if let Some(SubCommand::Notes(ref notes_args)) = args.command {
        return notes_cli::run_notes_command(notes_args, args);
    }
    if let Some(SubCommand::Logs(ref logs_args)) = args.command {
        return logs_cli::run_logs_command(logs_args);
    }

    let stdin_tty = io::stdin().is_terminal();
    let stdout_tty = io::stdout().is_terminal();
    let colorize = init_color_mode(&args.color, args.no_color);

    let workers = args
        .jobs
        .unwrap_or_else(streaming::default_worker_count)
        .max(1);
    streaming::init_thread_pool(workers);

    let (explicit_cmd, git_revs, pathspecs, explicit_format, diff_opt) = match &args.command {
        Some(SubCommand::Review {
            revision: sub_revision,
        }) => {
            let mut ga = args.revision.git_revs.clone();
            ga.extend(sub_revision.git_revs.iter().cloned());
            let mut ps = args.revision.pathspecs.clone();
            ps.extend(sub_revision.pathspecs.iter().cloned());
            (
                Some("review"),
                ga,
                ps,
                resolve_explicit_format(
                    args.json,
                    args.jsonl,
                    args.markdown,
                    args.raw,
                    args.structure,
                ),
                args.diff.clone(),
            )
        }
        Some(SubCommand::Parse {
            diff,
            json,
            jsonl,
            markdown,
            raw,
            structure,
            resolved: _,
            all: _,
            show_source: _,
        }) => {
            let format = resolve_explicit_format(
                *json || args.json,
                *jsonl || args.jsonl,
                *markdown || args.markdown,
                *raw || args.raw,
                *structure || args.structure,
            )
            .or(Some(OneShotMode::Json));
            (
                Some("parse"),
                Vec::new(),
                Vec::new(),
                format,
                diff.clone().or_else(|| args.diff.clone()),
            )
        }
        None => (
            None,
            args.revision.git_revs.clone(),
            args.revision.pathspecs.clone(),
            resolve_explicit_format(
                args.json,
                args.jsonl,
                args.markdown,
                args.raw,
                args.structure,
            ),
            args.diff.clone(),
        ),
        Some(SubCommand::Notes(_) | SubCommand::Logs(_)) => unreachable!(),
    };

    let show_resolved = match &args.command {
        Some(SubCommand::Parse { resolved, all, .. }) => {
            *resolved || *all || args.resolved || args.all
        }
        _ => args.resolved || args.all,
    };
    let show_source = match &args.command {
        Some(SubCommand::Parse { show_source, .. }) => *show_source || args.show_source,
        _ => args.show_source,
    };

    let no_tui = args.no_tui || args.pager || args.left || args.right || explicit_format.is_some();

    // Direct path diffing: `diffuse <file1> <file2>` or `diffuse <dir1>
    // <dir2>`.
    if explicit_cmd.is_none() && git_revs.len() == 2 {
        let p1 = Path::new(&git_revs[0]);
        let p2 = Path::new(&git_revs[1]);
        if p1.exists() && p2.exists() {
            return dispatch_path_diff(
                args,
                p1,
                p2,
                &pathspecs,
                explicit_format,
                show_resolved,
                show_source,
                no_tui,
                stdin_tty,
                stdout_tty,
                colorize,
            );
        }
    }

    let (has_piped_stdin, reader) =
        if explicit_cmd.is_none() && !stdin_tty && git_revs.is_empty() && diff_opt.is_none() {
            use std::io::Read;
            let mut buf = [0u8; 4096];
            match io::stdin().read(&mut buf) {
                Ok(n) if n > 0 && !buf[..n].trim_ascii().is_empty() => {
                    let chained =
                        io::BufReader::new(io::Cursor::new(buf[..n].to_vec()).chain(io::stdin()));
                    (
                        true,
                        Some(Box::new(chained) as Box<dyn io::BufRead + Send + 'static>),
                    )
                }
                _ => (false, None),
            }
        } else {
            (false, None)
        };

    let is_diff_stream = match explicit_cmd {
        Some("parse") => true,
        Some("review") => false,
        _ => route_mode(diff_opt.as_deref(), &git_revs, stdin_tty, has_piped_stdin),
    };

    if is_diff_stream {
        return dispatch_diff_stream(
            args,
            reader,
            diff_opt.as_deref(),
            &pathspecs,
            explicit_format,
            show_resolved,
            show_source,
            no_tui,
            stdin_tty,
            stdout_tty,
            colorize,
        );
    }

    dispatch_git_review(
        args,
        &git_revs,
        &pathspecs,
        explicit_format,
        show_resolved,
        show_source,
        no_tui,
        stdin_tty,
        stdout_tty,
        colorize,
    )
}

#[allow(clippy::too_many_arguments)]
fn dispatch_path_diff(
    args: &Args,
    p1: &Path,
    p2: &Path,
    pathspecs: &[OsString],
    explicit_format: Option<OneShotMode>,
    show_resolved: bool,
    show_source: bool,
    no_tui: bool,
    stdin_tty: bool,
    stdout_tty: bool,
    colorize: bool,
) -> io::Result<()> {
    if let Err(missing) = validate_disk_pathspecs(p1, p2, pathspecs) {
        report_missing_pathspecs_and_exit(&missing);
    }

    let res = diff_paths_with_pathspecs(
        p1,
        p2,
        pathspecs,
        args.context as u32,
        diffuse::git::WhitespaceMode::TrimEquality,
    )?;

    let (notes_path, notes_format) =
        resolve_notes_location(args.notes_file.clone(), None, args.repo_key.as_deref());

    let subject = ReviewSubject::Paths {
        old: p1.to_path_buf(),
        new: p2.to_path_buf(),
    };
    let notes_scope = ReviewSpec::resolve_notes_scope(
        &subject,
        notes_path,
        args.repo_key.clone(),
        args.rev_key.clone(),
    )
    .with_format(notes_format);
    let loaded_db = notes_scope.load();
    let spec = ReviewSpec {
        subject,
        paths: pathspecs.to_vec(),
        notes: Some(notes_scope),
    };

    let is_tui = !no_tui && stdout_tty && is_terminal_interactive(stdin_tty);
    let include_raw_hunks = is_tui
        || matches!(
            explicit_format,
            Some(OneShotMode::Raw | OneShotMode::Markdown)
        );

    let pipeline_opts = PipelineOptions::default()
        .with_notes(Some(loaded_db), spec.rev_key().map(ToString::to_string))
        .with_repo_key(spec.repo_key().map(ToString::to_string))
        .with_show_resolved(show_resolved)
        .with_visual_context(args.context)
        .with_expand_lines(args.expand_lines)
        .with_token_product_cap(args.token_product_cap)
        .with_cluster_product_cap(args.cluster_budget)
        .with_include_raw_hunks(include_raw_hunks)
        .with_retain_content(is_tui);

    if is_tui {
        let consumer = stream_parsed_files(
            res.files,
            Some(res.new_content),
            Some(res.old_content),
            pipeline_opts,
            args.jobs,
        );
        let theme = resolve_tui_theme(args.theme.as_deref());
        let initial_out = PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        run_tui(
            initial_out,
            Some(consumer.into_receiver()),
            None,
            spec,
            args.expand_lines,
            theme,
            show_resolved,
            show_source,
            false,
            args.resolved_expand_mods(true),
            args.line_number_width,
            args.explicit_side_by_side(),
        )?;
        return Ok(());
    }

    let one_shot = OneShotPlan::from_args(
        args,
        explicit_format.unwrap_or(OneShotMode::Pager),
        show_resolved,
        show_source,
        stdout_tty,
        colorize,
    );
    let mapper = one_shot.make_mapper();
    let consumer = stream_parsed_files_mapped(
        res.files,
        Some(res.new_content),
        Some(res.old_content),
        pipeline_opts,
        args.jobs,
        mapper,
    );
    write_one_shot_stream(consumer, &one_shot, None)
}

#[allow(clippy::too_many_arguments)]
fn dispatch_diff_stream(
    args: &Args,
    reader: Option<Box<dyn io::BufRead + Send + 'static>>,
    diff_opt: Option<&Path>,
    pathspecs: &[OsString],
    explicit_format: Option<OneShotMode>,
    show_resolved: bool,
    show_source: bool,
    no_tui: bool,
    stdin_tty: bool,
    stdout_tty: bool,
    colorize: bool,
) -> io::Result<()> {
    let (notes_path, notes_format) =
        resolve_notes_location(args.notes_file.clone(), None, args.repo_key.as_deref());

    let subject = match diff_opt {
        Some(path) => ReviewSubject::PatchFile(path.to_path_buf()),
        None => ReviewSubject::DiffStream {
            label: "<stdin>".to_string(),
        },
    };
    let notes_scope = ReviewSpec::resolve_notes_scope(
        &subject,
        notes_path,
        args.repo_key.clone(),
        args.rev_key.clone(),
    )
    .with_format(notes_format);
    let loaded_db = notes_scope.load();
    let spec = ReviewSpec {
        subject,
        paths: pathspecs.to_vec(),
        notes: Some(notes_scope),
    };

    let is_tui = !no_tui && stdout_tty && is_terminal_interactive(stdin_tty);
    let include_raw_hunks = is_tui
        || matches!(
            explicit_format,
            Some(OneShotMode::Raw | OneShotMode::Markdown)
        );

    let pipeline_opts = PipelineOptions::default()
        .with_notes(Some(loaded_db), spec.rev_key().map(ToString::to_string))
        .with_repo_key(spec.repo_key().map(ToString::to_string))
        .with_show_resolved(show_resolved)
        .with_visual_context(args.context)
        .with_expand_lines(args.expand_lines)
        .with_token_product_cap(args.token_product_cap)
        .with_cluster_product_cap(args.cluster_budget)
        .with_include_raw_hunks(include_raw_hunks)
        .with_retain_content(is_tui);

    if is_tui {
        let paths_owned = pathspecs.to_vec();
        let (consumer, parse_outcome) = if let Some(path) = diff_opt {
            let file = fs::File::open(path)?;
            stream_diff_reader_with_paths(
                io::BufReader::new(file),
                paths_owned,
                pipeline_opts,
                args.jobs,
                args.old_dir.clone(),
                args.new_dir.clone(),
            )
        } else if let Some(r) = reader {
            stream_diff_reader_with_paths(
                r,
                paths_owned,
                pipeline_opts,
                args.jobs,
                args.old_dir.clone(),
                args.new_dir.clone(),
            )
        } else {
            stream_diff_reader_with_paths(
                io::BufReader::new(io::stdin()),
                paths_owned,
                pipeline_opts,
                args.jobs,
                args.old_dir.clone(),
                args.new_dir.clone(),
            )
        };
        let theme = resolve_tui_theme(args.theme.as_deref());
        let initial_out = PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        run_tui(
            initial_out,
            Some(consumer.into_receiver()),
            Some(StreamMeta::Diff(parse_outcome)),
            spec,
            args.expand_lines,
            theme,
            show_resolved,
            show_source,
            false,
            args.resolved_expand_mods(true),
            args.line_number_width,
            args.explicit_side_by_side(),
        )?;
        return Ok(());
    }

    let one_shot = OneShotPlan::from_args(
        args,
        explicit_format.unwrap_or(OneShotMode::Pager),
        show_resolved,
        show_source,
        stdout_tty,
        colorize,
    );
    let mapper = one_shot.make_mapper();
    let paths_owned = pathspecs.to_vec();
    let (consumer, parse_outcome) = if let Some(path) = diff_opt {
        let file = fs::File::open(path)?;
        stream_diff_reader_batch_mapped_with_paths(
            io::BufReader::new(file),
            paths_owned,
            pipeline_opts,
            args.jobs,
            args.old_dir.clone(),
            args.new_dir.clone(),
            mapper,
        )
    } else if let Some(r) = reader {
        stream_diff_reader_batch_mapped_with_paths(
            r,
            paths_owned,
            pipeline_opts,
            args.jobs,
            args.old_dir.clone(),
            args.new_dir.clone(),
            mapper,
        )
    } else {
        stream_diff_reader_batch_mapped_with_paths(
            io::BufReader::new(io::stdin()),
            paths_owned,
            pipeline_opts,
            args.jobs,
            args.old_dir.clone(),
            args.new_dir.clone(),
            mapper,
        )
    };

    write_one_shot_stream(consumer, &one_shot, None)?;
    check_stream_parse_outcome(parse_outcome);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn dispatch_git_review(
    args: &Args,
    git_revs: &[OsString],
    pathspecs: &[OsString],
    explicit_format: Option<OneShotMode>,
    show_resolved: bool,
    show_source: bool,
    no_tui: bool,
    stdin_tty: bool,
    stdout_tty: bool,
    colorize: bool,
) -> io::Result<()> {
    let repo_root = env::current_dir()?;
    if !is_inside_work_tree(&repo_root) {
        eprintln!(
            "diffuse: not a git repository (or any of the parent directories): {}",
            repo_root.display()
        );
        process::exit(2);
    }
    let rev_strings: Vec<String> = git_revs
        .iter()
        .map(|r| r.to_string_lossy().into_owned())
        .collect();
    let git_repo = Repository::open(&repo_root).or_else(|_| Repository::discover(&repo_root));
    let compare = match &git_repo {
        Ok(r) => GitCompare::resolve(r, &rev_strings, args.staged),
        Err(_) => GitCompare::from_args(&rev_strings, args.staged),
    };
    if !pathspecs.is_empty()
        && let Ok(ref r) = git_repo
        && let Err(missing) = validate_git_pathspecs(&repo_root, r, &compare, pathspecs)
    {
        report_missing_pathspecs_and_exit(&missing);
    }
    let (notes_path, notes_format) = resolve_notes_location(
        args.notes_file.clone(),
        Some(&repo_root),
        args.repo_key.as_deref(),
    );

    let canonical_root = diffuse_git::path::canonicalize_path(&repo_root);
    let subject = ReviewSubject::Git {
        root: canonical_root,
        compare: compare.clone(),
    };
    let notes_scope: NotesScope = ReviewSpec::resolve_notes_scope(
        &subject,
        notes_path,
        args.repo_key.clone(),
        args.rev_key.clone(),
    )
    .with_format(notes_format);
    let loaded_db = notes_scope.load();
    let spec = ReviewSpec {
        subject,
        paths: pathspecs.to_vec(),
        notes: Some(notes_scope),
    };

    let is_tui = !no_tui && stdout_tty && is_terminal_interactive(stdin_tty);
    let include_raw_hunks = is_tui
        || matches!(
            explicit_format,
            Some(OneShotMode::Raw | OneShotMode::Markdown)
        );

    let pipeline_opts = PipelineOptions::default()
        .with_notes(Some(loaded_db), spec.rev_key().map(ToString::to_string))
        .with_repo_key(spec.repo_key().map(ToString::to_string))
        .with_show_resolved(show_resolved)
        .with_visual_context(args.context)
        .with_expand_lines(args.expand_lines)
        .with_token_product_cap(args.token_product_cap)
        .with_cluster_product_cap(args.cluster_budget)
        .with_include_raw_hunks(include_raw_hunks)
        .with_retain_content(is_tui);

    if !no_tui && stdout_tty && is_terminal_interactive(stdin_tty) {
        let theme = resolve_tui_theme(args.theme.as_deref());
        let (consumer, meta_rx) = spawn_git_compare_stream_pipeline(
            repo_root,
            compare,
            pathspecs.to_vec(),
            ENGINE_CONTEXT,
            pipeline_opts
                .with_lazy_collapsed(true)
                .with_show_resolved(true),
            args.jobs,
        );
        let initial_out = PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        run_tui(
            initial_out,
            Some(consumer.into_receiver()),
            Some(StreamMeta::Git(meta_rx)),
            spec,
            args.expand_lines,
            theme,
            show_resolved,
            show_source,
            !args.no_watch,
            args.resolved_expand_mods(true),
            args.line_number_width,
            args.explicit_side_by_side(),
        )?;
        return Ok(());
    }

    let one_shot = OneShotPlan::from_args(
        args,
        explicit_format.unwrap_or(OneShotMode::Pager),
        show_resolved,
        show_source,
        stdout_tty,
        colorize,
    );
    let mapper = one_shot.make_mapper();
    let (consumer, meta_rx) = spawn_git_compare_stream_pipeline_mapped(
        repo_root,
        compare,
        pathspecs.to_vec(),
        ENGINE_CONTEXT,
        pipeline_opts,
        args.jobs,
        mapper,
    );

    write_one_shot_stream(consumer, &one_shot, Some(meta_rx))
}

fn resolve_explicit_format(
    json: bool,
    jsonl: bool,
    markdown: bool,
    raw: bool,
    structure: bool,
) -> Option<OneShotMode> {
    if markdown {
        Some(OneShotMode::Markdown)
    } else if raw {
        Some(OneShotMode::Raw)
    } else if structure {
        Some(OneShotMode::Structure)
    } else if jsonl {
        Some(OneShotMode::Jsonl)
    } else if json {
        Some(OneShotMode::Json)
    } else {
        None
    }
}

/// Pager output is the terminal the user is reading, so it may ask the
/// terminal for its background once; every other one-shot mode stays
/// query-free and relies on the environment indicators alone.
fn one_shot_target(args: &Args, mode: OneShotMode) -> ThemeTarget {
    if matches!(
        mode,
        OneShotMode::Json | OneShotMode::Jsonl | OneShotMode::Structure
    ) {
        return ThemeTarget::Batch;
    }
    if args.pager || args.no_tui || mode == OneShotMode::Pager {
        ThemeTarget::Pager
    } else {
        ThemeTarget::Batch
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OneShotMode {
    Json,
    Jsonl,
    Markdown,
    Raw,
    Structure,
    Pager,
}

struct OneShotPlan {
    mode: OneShotMode,
    theme: DiffuseTheme,
    colorize: bool,
    term_width: usize,
    expand_mods: Option<bool>,
    line_number_width: Option<usize>,
    side_by_side: bool,
    projection: Option<GutterSide>,
    context: usize,
    md_opts: MarkdownOptions,
}

enum OneShotItem {
    Bytes(Vec<u8>),
    Markdown(MarkdownFileSummary, String),
}

impl OneShotPlan {
    fn from_args(
        args: &Args,
        mode: OneShotMode,
        show_resolved: bool,
        show_source: bool,
        stdout_tty: bool,
        colorize: bool,
    ) -> Self {
        let theme = resolve_theme(args.theme.as_deref(), one_shot_target(args, mode));
        let term_width = if matches!(mode, OneShotMode::Raw | OneShotMode::Pager) {
            detect_terminal_width()
        } else {
            0
        };
        let expand_mods = args.resolved_expand_mods(true);
        let projection = args.explicit_projection();
        let side_by_side = if projection.is_some() {
            false
        } else {
            args.resolved_side_by_side(term_width)
        };
        let md_colorize = if colorize {
            if args.color == "always" {
                true
            } else {
                stdout_tty
            }
        } else {
            false
        };
        let md_opts = MarkdownOptions {
            colorize: md_colorize,
            theme,
            show_resolved_notes: show_resolved,
            show_source,
            ..MarkdownOptions::default()
        };
        Self {
            mode,
            theme,
            colorize,
            term_width,
            expand_mods,
            line_number_width: args.line_number_width,
            side_by_side,
            projection,
            context: args.context,
            md_opts,
        }
    }

    /// Build a worker-side mapper closure that renders or serializes each
    /// `OutputFile` in parallel on the exact worker thread that produced it.
    fn make_mapper(&self) -> impl Fn(usize, OutputFile) -> OneShotItem + Send + Sync + 'static {
        let mode = self.mode;
        let theme = self.theme;
        let colorize = self.colorize;
        let term_width = self.term_width;
        let expand_mods = self.expand_mods;
        let line_number_width = self.line_number_width;
        let side_by_side = self.side_by_side;
        let projection = self.projection;
        let context = self.context;
        let md_opts = self.md_opts.clone();

        move |idx: usize, file: OutputFile| match mode {
            OneShotMode::Json => {
                let bytes =
                    serde_json::to_vec(&file).expect("OutputFile JSON serialization cannot fail");
                OneShotItem::Bytes(bytes)
            }
            OneShotMode::Jsonl => {
                let mut buf = Vec::with_capacity(4096);
                emit_file_jsonl(&file, &mut buf)
                    .expect("in-memory JSONL serialization cannot fail");
                OneShotItem::Bytes(buf)
            }
            OneShotMode::Markdown => {
                let summary = summarize_file_markdown(&file);
                let body = render_file_markdown(&file, &md_opts);
                OneShotItem::Markdown(summary, body)
            }
            OneShotMode::Raw => {
                let mut rendered = render_raw_file_diff_with_width(&file, None, &theme, term_width);
                if !colorize {
                    rendered = strip_ansi(&rendered);
                }
                OneShotItem::Bytes(rendered.into_bytes())
            }
            OneShotMode::Structure => OneShotItem::Bytes(render_file_structure(&file).into_bytes()),
            OneShotMode::Pager => {
                // Stream each file as it is parsed. The total is only known
                // once the stream ends, so the banner carries the position
                // alone, exactly as the TUI does before the total is known.
                let badge = Badge { idx, total: None };
                let mut rendered = match projection {
                    Some(side) => {
                        let projected = match side {
                            GutterSide::Left => file.project_left(context),
                            GutterSide::Right => file.project_right(context),
                            GutterSide::Auto => unreachable!(),
                        };
                        let Some(projected_file) = projected else {
                            return OneShotItem::Bytes(Vec::new());
                        };
                        render_file_diff_projected(
                            &projected_file,
                            Some(badge),
                            &theme,
                            true,
                            term_width,
                            expand_mods,
                            line_number_width,
                            side,
                        )
                    }
                    None => render_file_diff_with_all_options(
                        &file,
                        Some(badge),
                        &theme,
                        true,
                        term_width,
                        expand_mods,
                        line_number_width,
                        side_by_side,
                    ),
                };
                if !colorize {
                    rendered = strip_ansi(&rendered);
                }
                OneShotItem::Bytes(rendered.into_bytes())
            }
        }
    }
}

fn check_git_meta(meta_rx: Option<Receiver<Result<GitRepoMeta, String>>>) {
    if let Some(rx) = meta_rx
        && let Ok(Err(e)) = rx.recv()
    {
        eprintln!("diffuse: {e}");
        process::exit(2);
    }
}

fn write_one_shot_stream(
    consumer: streaming::StreamingConsumer<OneShotItem>,
    plan: &OneShotPlan,
    meta_rx: Option<Receiver<Result<GitRepoMeta, String>>>,
) -> io::Result<()> {
    let mut stdout = io::BufWriter::with_capacity(64 * 1024, io::stdout().lock());

    match plan.mode {
        OneShotMode::Json => {
            let mut wrote_header = false;
            for item in consumer {
                let OneShotItem::Bytes(bytes) = item else {
                    unreachable!();
                };
                let prefix: &[u8] = if !wrote_header {
                    wrote_header = true;
                    b"{\"files\":["
                } else {
                    b","
                };
                if let Err(e) = stdout
                    .write_all(prefix)
                    .and_then(|()| stdout.write_all(&bytes))
                {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e);
                }
            }
            check_git_meta(meta_rx);
            let trailer: &[u8] = if wrote_header {
                b"]}\n"
            } else {
                b"{\"files\":[]}\n"
            };
            if let Err(e) = stdout.write_all(trailer).and_then(|()| stdout.flush())
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
        OneShotMode::Jsonl | OneShotMode::Pager | OneShotMode::Structure => {
            for item in consumer {
                let OneShotItem::Bytes(bytes) = item else {
                    unreachable!();
                };
                if let Err(e) = stdout.write_all(&bytes) {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e);
                }
            }
            check_git_meta(meta_rx);
            if let Err(e) = stdout.flush()
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
        OneShotMode::Raw => {
            for item in consumer {
                let OneShotItem::Bytes(bytes) = item else {
                    unreachable!();
                };
                if let Err(e) = stdout.write_all(&bytes) {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e);
                }
            }
            check_git_meta(meta_rx);
            let res = if plan.colorize {
                stdout.write_all(b"\x1b[0m").and_then(|()| stdout.flush())
            } else {
                stdout.flush()
            };
            if let Err(e) = res
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
        OneShotMode::Markdown => {
            let mut summaries = Vec::new();
            let mut bodies = Vec::new();
            for item in consumer {
                let OneShotItem::Markdown(summary, body) = item else {
                    unreachable!();
                };
                summaries.push(summary);
                bodies.push(body);
            }
            check_git_meta(meta_rx);
            let header = render_markdown_summary(&summaries, &plan.md_opts);
            if let Err(e) = stdout.write_all(header.as_bytes()) {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    return Ok(());
                }
                return Err(e);
            }
            for (idx, body) in bodies.iter().enumerate() {
                if idx > 0
                    && let Err(e) = stdout.write_all(b"\n")
                {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e);
                }
                if let Err(e) = stdout.write_all(body.as_bytes()) {
                    if e.kind() == io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e);
                }
            }
            if let Err(e) = stdout.flush()
                && e.kind() != io::ErrorKind::BrokenPipe
            {
                return Err(e);
            }
        }
    }

    // A background reply that arrives while printing would otherwise be read
    // by the shell as typed text.
    discard_pending_terminal_input();
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn one_shot_target_uses_pager_for_pager_mode_without_explicit_flag() {
        let args = Args::try_parse_from(["diffuse"]).expect("parse default args");
        assert!(!args.pager && !args.no_tui);
        assert_eq!(
            one_shot_target(&args, OneShotMode::Pager),
            ThemeTarget::Pager
        );
        assert_eq!(
            one_shot_target(&args, OneShotMode::Json),
            ThemeTarget::Batch
        );
        assert_eq!(
            one_shot_target(&args, OneShotMode::Jsonl),
            ThemeTarget::Batch
        );
        assert_eq!(
            one_shot_target(&args, OneShotMode::Structure),
            ThemeTarget::Batch
        );
    }
}
