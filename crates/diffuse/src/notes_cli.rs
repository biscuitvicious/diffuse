//! CLI handlers for the `diffuse notes` subcommand suite.

use std::{env, io, process};

use diffuse::{git::is_inside_work_tree, prelude::*};

use crate::{Args, NotesAction, NotesArgs};

pub mod add;
pub mod format;
pub mod list;
pub mod mutate;
pub mod span;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub use format::{format_note_text, format_rows_with_context};
#[cfg(test)]
pub(crate) use span::relocate_span;

pub fn run_notes_command(notes_args: &NotesArgs, args: &Args) -> io::Result<()> {
    let current_dir = env::current_dir()?;
    let repo = if is_inside_work_tree(&current_dir) {
        Repo::from_root(&current_dir).with_key_opt(args.repo_key.clone())
    } else if let Some(key) = args.repo_key.clone().filter(|k| !k.is_empty()) {
        Repo::from_key(key)
    } else {
        Repo::default()
    };

    let (notes_path, notes_format) = resolve_notes_location(
        args.notes_file.clone(),
        repo.root(),
        args.repo_key.as_deref(),
    );
    let repo_key = repo.key().map(ToString::to_string);
    if notes_format == NotesStorageFormat::RepoKey && repo_key.is_none() {
        eprintln!(
            "diffuse: not in a git repository; specify --repo-key <KEY> (or --notes-file <PATH>) to manage notes outside a repository"
        );
        process::exit(1);
    }
    let repo_key = repo_key.as_deref();
    let mut db = NotesDB::load(&notes_path, notes_format, repo_key);

    match &notes_args.action {
        None | Some(NotesAction::List { .. }) => list::handle_list(
            notes_args.action.as_ref(),
            notes_args,
            args,
            &db,
            &notes_path,
            notes_format,
            repo,
            repo_key,
            &current_dir,
        ),
        Some(NotesAction::Add {
            target,
            old,
            new,
            message,
            text,
            status,
            json,
            rev,
        }) => add::handle_add(
            target,
            old,
            new,
            message,
            text,
            status,
            *json,
            rev,
            notes_args,
            args,
            &mut db,
            &notes_path,
            notes_format,
            repo,
            repo_key,
            &current_dir,
        ),
        Some(NotesAction::Show {
            id,
            show_source,
            json,
            markdown,
        }) => mutate::handle_show(id, *show_source, *json, *markdown, args, &db),
        Some(NotesAction::Reply {
            id,
            message,
            text,
            status,
            resolve,
        }) => mutate::handle_reply(
            id,
            message,
            text,
            status,
            *resolve,
            &mut db,
            &notes_path,
            notes_format,
            repo_key,
        ),
        Some(NotesAction::Progress { id }) => {
            mutate::handle_progress(id, &mut db, &notes_path, notes_format, repo_key)
        }
        Some(NotesAction::Resolve { id }) => {
            mutate::handle_resolve(id, &mut db, &notes_path, notes_format, repo_key)
        }
        Some(NotesAction::Open { id }) | Some(NotesAction::Reopen { id }) => {
            mutate::handle_open(id, &mut db, &notes_path, notes_format, repo_key)
        }
        Some(NotesAction::Status { id, status }) => {
            mutate::handle_status(id, status, &mut db, &notes_path, notes_format, repo_key)
        }
    }
}
