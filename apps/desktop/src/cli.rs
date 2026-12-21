use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use reviu_core::app::guide_author::{self, BriefInput, ImageSource, PrepareContext, shell_quote};
use reviu_core::app::state::{Ports, Tab};
use reviu_core::domain::guide::GuideProblem;
use reviu_core::domain::workspace::{Repo, Workspace};
use reviu_core::ports::Snapshot;

const USAGE: &str = "\
Usage:
  reviu guide brief [--workspace <path>]
  reviu guide plan <title>... [--workspace <path>]
  reviu guide check <file> [--workspace <path>]
  reviu guide save <file> [--workspace <path>]
  reviu guide show [--workspace <path>]
  reviu guide --help";

const OPEN_USAGE: &str = "\
Usage:
  reviu open [--workspace <path>] [--guide]

Shows the workspace that holds <path> (default: the current directory) in the
running Reviu, or starts Reviu first. --guide opens its Guide tab.";

#[derive(Debug, PartialEq, Eq)]
pub enum OpenInvocation {
    Open { workspace: PathBuf, tab: Tab },
    Help,
    Usage,
}

pub fn parse_open(args: &[OsString], cwd: &Path) -> OpenInvocation {
    let mut workspace = None;
    let mut tab = Tab::Code;
    let mut rest = args.iter();
    while let Some(argument) = rest.next() {
        let value = if argument == "--workspace" {
            rest.next().cloned()
        } else if let Some(value) = argument
            .to_str()
            .and_then(|text| text.strip_prefix("--workspace="))
        {
            Some(OsString::from(value))
        } else if argument == "--guide" {
            tab = Tab::Guide;
            continue;
        } else if argument == "--help" || argument == "-h" {
            return OpenInvocation::Help;
        } else {
            return OpenInvocation::Usage;
        };
        match value {
            Some(value) if !value.is_empty() && workspace.is_none() => {
                workspace = Some(PathBuf::from(value));
            }
            _ => return OpenInvocation::Usage,
        }
    }
    let path = workspace.map_or_else(|| cwd.to_path_buf(), |path| absolute(cwd, &path));
    OpenInvocation::Open {
        workspace: fs::canonicalize(&path).unwrap_or(path),
        tab,
    }
}

pub fn print_open_usage(out: &mut dyn Write) {
    let _ = writeln!(out, "{OPEN_USAGE}");
}

enum Invocation {
    Help,
    Brief {
        workspace: Option<PathBuf>,
    },
    Plan {
        stops: Vec<String>,
        workspace: Option<PathBuf>,
    },
    Check {
        file: PathBuf,
        workspace: Option<PathBuf>,
    },
    Save {
        file: PathBuf,
        workspace: Option<PathBuf>,
    },
    Show {
        workspace: Option<PathBuf>,
    },
}

enum ParseError {
    Help,
    Usage,
}

struct FsImages;

impl ImageSource for FsImages {
    fn canonical_path(&self, path: &Path) -> Result<PathBuf, String> {
        path.canonicalize()
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    fn validate_image(&self, path: &Path) -> Result<(), String> {
        reviu_store::validate_guide_image(path).map_err(|error| error.to_string())
    }
}

pub fn workspace_directory(args: &[OsString], cwd: &Path) -> PathBuf {
    let workspace = if args.get(1) == Some(&OsString::from("guide")) {
        match parse_guide_args(&args[2..]) {
            Ok(Invocation::Brief { workspace })
            | Ok(Invocation::Plan { workspace, .. })
            | Ok(Invocation::Check { workspace, .. })
            | Ok(Invocation::Save { workspace, .. })
            | Ok(Invocation::Show { workspace }) => workspace,
            _ => None,
        }
    } else {
        None
    };
    match workspace {
        Some(path) => absolute(cwd, &path),
        None => cwd.to_path_buf(),
    }
}

pub fn run(
    args: impl IntoIterator<Item = OsString>,
    ports: &Ports,
    cwd: &Path,
    thread_id: Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    let args: Vec<OsString> = args.into_iter().collect();
    if args.len() < 2 || args[1] != OsStr::new("guide") {
        return print_usage_to(err, 2);
    }
    match parse_guide_args(&args[2..]) {
        Ok(Invocation::Help) | Err(ParseError::Help) => print_usage_to(out, 0),
        Err(ParseError::Usage) => print_usage_to(err, 2),
        Ok(invocation) => execute(invocation, ports, cwd, thread_id, out, err),
    }
}

fn parse_guide_args(rest: &[OsString]) -> Result<Invocation, ParseError> {
    let Some((command, args)) = rest.split_first() else {
        return Err(ParseError::Usage);
    };
    let command = command.to_str().ok_or(ParseError::Usage)?;
    match command {
        "--help" | "-h" => Ok(Invocation::Help),
        "brief" | "plan" | "check" | "save" | "show" => parse_command(command, args),
        _ => Err(ParseError::Usage),
    }
}

fn parse_command(command: &str, args: &[OsString]) -> Result<Invocation, ParseError> {
    let mut workspace = None;
    let mut positional = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "--help" || argument == "-h" {
            return Err(ParseError::Help);
        }
        if argument == "--workspace" {
            index += 1;
            let Some(value) = args.get(index) else {
                return Err(ParseError::Usage);
            };
            if value.is_empty() || workspace.replace(PathBuf::from(value)).is_some() {
                return Err(ParseError::Usage);
            }
        } else if let Some(value) = argument
            .to_str()
            .and_then(|text| text.strip_prefix("--workspace="))
        {
            if value.is_empty() || workspace.replace(PathBuf::from(value)).is_some() {
                return Err(ParseError::Usage);
            }
        } else if argument.to_str().is_some_and(|text| text.starts_with('-')) {
            return Err(ParseError::Usage);
        } else {
            positional.push(PathBuf::from(argument));
        }
        index += 1;
    }
    match command {
        "brief" | "show" => {
            if !positional.is_empty() {
                return Err(ParseError::Usage);
            }
            if command == "brief" {
                Ok(Invocation::Brief { workspace })
            } else {
                Ok(Invocation::Show { workspace })
            }
        }
        "plan" => {
            let stops: Option<Vec<String>> = positional
                .iter()
                .map(|title| title.to_str().map(|title| title.trim().to_string()))
                .collect();
            match stops {
                Some(stops) if !stops.is_empty() && stops.iter().all(|title| !title.is_empty()) => {
                    Ok(Invocation::Plan { stops, workspace })
                }
                _ => Err(ParseError::Usage),
            }
        }
        "check" | "save" => {
            if positional.len() != 1 {
                return Err(ParseError::Usage);
            }
            let file = positional.remove(0);
            if command == "check" {
                Ok(Invocation::Check { file, workspace })
            } else {
                Ok(Invocation::Save { file, workspace })
            }
        }
        _ => Err(ParseError::Usage),
    }
}

fn execute(
    invocation: Invocation,
    ports: &Ports,
    cwd: &Path,
    thread_id: Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    match invocation {
        Invocation::Help => print_usage_to(out, 0),
        Invocation::Brief { workspace } => run_brief(ports, cwd, workspace.as_deref(), out, err),
        Invocation::Plan { stops, workspace } => {
            run_plan(&stops, ports, cwd, workspace.as_deref(), out, err)
        }
        Invocation::Show { workspace } => run_show(ports, cwd, workspace.as_deref(), out, err),
        Invocation::Check { file, workspace } => finish_draft(
            Goal::Check,
            &file,
            workspace.as_deref(),
            ports,
            cwd,
            out,
            err,
        ),
        Invocation::Save { file, workspace } => finish_draft(
            Goal::Save { thread_id },
            &file,
            workspace.as_deref(),
            ports,
            cwd,
            out,
            err,
        ),
    }
}

fn run_brief(
    ports: &Ports,
    cwd: &Path,
    workspace: Option<&Path>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    let (repo, workspace) = match resolve_workspace(ports, cwd, workspace) {
        Ok(found) => found,
        Err(message) => return fail(err, message),
    };
    let change = match guide_author::guide_change(
        ports.vcs.as_ref(),
        &repo,
        &workspace,
        Snapshot::Refresh,
    ) {
        Ok(change) => change,
        Err(error) => return fail(err, error),
    };
    let settings = match ports.settings.load() {
        Ok(settings) => settings,
        Err(error) => return fail(err, error),
    };
    let repository_rules = match ports.settings.guide_rules(&repo) {
        Ok(rules) => rules,
        Err(error) => return fail(err, error),
    };
    // An unreadable guide is a reason to write a new one, not to withhold the brief.
    let guide = ports
        .guides
        .load(&repo, &workspace.name)
        .map_err(|error| error.to_string());
    let current_exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            return fail(
                err,
                format!("cannot locate the running executable: {error}"),
            );
        }
    };
    let command = guide_command(&current_exe, std::env::var_os("PATH").as_deref());
    let text = guide_author::brief(&BriefInput {
        command: &command,
        workspace: &workspace,
        diff: &change.diff,
        stacked_on: change.stacked_on.as_deref(),
        settings: &settings,
        general_rules: &settings.guide_rules,
        repository_rules: &repository_rules,
        guide: guide.as_ref().map(Option::as_ref).map_err(Clone::clone),
    });
    let _ = write!(out, "{text}");
    if !text.ends_with('\n') {
        let _ = writeln!(out);
    }
    ExitCode::SUCCESS
}

fn run_plan(
    stops: &[String],
    ports: &Ports,
    cwd: &Path,
    workspace: Option<&Path>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    let (repo, workspace) = match resolve_workspace(ports, cwd, workspace) {
        Ok(found) => found,
        Err(message) => return fail(err, message),
    };
    match ports.guides.save_plan(&repo, &workspace.name, stops) {
        Ok(()) => {
            let _ = writeln!(out, "ok");
            ExitCode::SUCCESS
        }
        Err(error) => fail(err, error),
    }
}

fn run_show(
    ports: &Ports,
    cwd: &Path,
    workspace: Option<&Path>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    let (repo, workspace) = match resolve_workspace(ports, cwd, workspace) {
        Ok(found) => found,
        Err(message) => return fail(err, message),
    };
    match ports.guides.load(&repo, &workspace.name) {
        Ok(Some(guide)) => match guide_author::show_guide(&guide) {
            Ok(json) => {
                let _ = writeln!(out, "{json}");
                ExitCode::SUCCESS
            }
            Err(error) => fail(err, error),
        },
        Ok(None) => fail(
            err,
            format!("no guide stored for workspace {}", workspace.name),
        ),
        Err(error) => fail(err, error),
    }
}

enum Goal {
    Check,
    Save { thread_id: Option<String> },
}

fn finish_draft(
    goal: Goal,
    file: &Path,
    workspace: Option<&Path>,
    ports: &Ports,
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> ExitCode {
    let (repo, workspace) = match resolve_workspace(ports, cwd, workspace) {
        Ok(found) => found,
        Err(message) => return fail(err, message),
    };
    let draft_path = absolute(cwd, file);
    let text = match fs::read_to_string(&draft_path) {
        Ok(text) => text,
        Err(error) => {
            return fail(
                err,
                format!("cannot read {}: {error}", draft_path.display()),
            );
        }
    };
    let draft = match guide_author::parse_draft(&text) {
        Ok(draft) => draft,
        Err(error) => {
            return fail(
                err,
                format!(
                    "{}:{}:{}: {error}",
                    draft_path.display(),
                    error.line(),
                    error.column()
                ),
            );
        }
    };
    let draft_dir = draft_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let (save, thread_id) = match goal {
        Goal::Check => (false, None),
        Goal::Save { thread_id } => (true, thread_id),
    };
    let context = PrepareContext {
        draft_dir: &draft_dir,
        thread_id,
        generated_at: now_rfc3339(),
        images: &FsImages,
    };
    let guide = match guide_author::prepare(
        ports.vcs.as_ref(),
        ports.guides.as_ref(),
        &repo,
        &workspace,
        draft,
        context,
    ) {
        Ok(guide) => guide,
        Err(problems) => return print_problems(out, &problems),
    };
    if !save {
        let _ = writeln!(out, "ok");
        return ExitCode::SUCCESS;
    }
    match ports.guides.save(&repo, &workspace.name, &guide) {
        Ok(()) => {
            let _ = writeln!(
                out,
                "{}",
                stored_guide_path(ports, &repo, &workspace.name).display()
            );
            ExitCode::SUCCESS
        }
        Err(error) => fail(err, error),
    }
}

fn resolve_workspace(
    ports: &Ports,
    cwd: &Path,
    requested: Option<&Path>,
) -> Result<(Repo, Workspace), String> {
    let raw = match requested {
        Some(path) => absolute(cwd, path),
        None => cwd.to_path_buf(),
    };
    let directory = fs::canonicalize(&raw)
        .map_err(|error| format!("cannot open workspace path {}: {error}", raw.display()))?;
    let metadata = fs::metadata(&directory).map_err(|error| {
        format!(
            "cannot read workspace path {}: {error}",
            directory.display()
        )
    })?;
    if !metadata.is_dir() {
        return Err(format!(
            "workspace path is not a directory: {}",
            directory.display()
        ));
    }
    let repo = ports
        .vcs
        .repo(&directory)
        .map_err(|error| error.to_string())?;
    let workspaces = ports
        .vcs
        .workspaces(&repo)
        .map_err(|error| error.to_string())?;
    let mut best: Option<(usize, Workspace)> = None;
    for workspace in workspaces {
        let Some(checkout) = workspace.checkout_path() else {
            continue;
        };
        let path = fs::canonicalize(checkout).unwrap_or_else(|_| checkout.to_path_buf());
        if !directory.starts_with(&path) {
            continue;
        }
        let depth = path.components().count();
        if best
            .as_ref()
            .is_none_or(|(best_depth, _)| depth > *best_depth)
        {
            best = Some((depth, workspace));
        }
    }
    let Some((_, workspace)) = best else {
        return Err(format!(
            "no workspace in {} contains {}",
            repo.root.display(),
            directory.display()
        ));
    };
    Ok((repo, workspace))
}

fn absolute(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

fn stored_guide_path(ports: &Ports, repo: &Repo, workspace: &str) -> PathBuf {
    ports
        .guides
        .images_dir(repo, workspace)
        .parent()
        .map(|directory| directory.join("guide.json"))
        .unwrap_or_else(|| PathBuf::from("guide.json"))
}

fn print_problems(out: &mut dyn Write, problems: &[GuideProblem]) -> ExitCode {
    for problem in problems {
        let _ = writeln!(out, "- {problem}");
    }
    ExitCode::from(1)
}

fn fail(err: &mut dyn Write, message: impl std::fmt::Display) -> ExitCode {
    let _ = writeln!(err, "error: {message}");
    ExitCode::from(1)
}

fn print_usage_to(out: &mut dyn Write, code: u8) -> ExitCode {
    let _ = writeln!(out, "{USAGE}");
    ExitCode::from(code)
}

pub fn guide_command(current_exe: &Path, path_var: Option<&OsStr>) -> String {
    let absolute = if current_exe.is_absolute() {
        current_exe.to_path_buf()
    } else {
        fs::canonicalize(current_exe).unwrap_or_else(|_| current_exe.to_path_buf())
    };
    let executable = fs::canonicalize(&absolute).unwrap_or_else(|_| absolute.clone());
    if let Some(path_var) = path_var {
        let name = format!("reviu{}", std::env::consts::EXE_SUFFIX);
        for directory in std::env::split_paths(path_var) {
            if directory.as_os_str().is_empty() {
                continue;
            }
            let candidate = directory.join(&name);
            if !candidate.is_file() {
                continue;
            }
            let same = fs::canonicalize(&candidate).is_ok_and(|resolved| resolved == executable);
            if same {
                return "reviu guide".to_string();
            }
            break;
        }
    }
    format!("{} guide", shell_quote(&absolute.to_string_lossy()))
}

fn now_rfc3339() -> String {
    rfc3339(SystemTime::now())
}

fn rfc3339(time: SystemTime) -> String {
    let elapsed = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = elapsed.as_secs();
    let days = (seconds / 86_400) as i64;
    let daytime = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = daytime / 3_600;
    let minute = (daytime % 3_600) / 60;
    let second = daytime % 60;
    let utc = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}");
    match elapsed.subsec_nanos() {
        0 => format!("{utc}Z"),
        nanos => format!("{utc}.{nanos:09}Z"),
    }
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use reviu_core::domain::settings::Settings;
    use reviu_core::domain::workspace::Repo;
    use reviu_core::ports::{
        GuideStore, PortError, ReviewStore, SettingsStore, ThreadInfo, Threads, Vcs,
    };
    use reviu_git::GitCli;
    use reviu_jj::JjCli;
    use reviu_store::FsStore;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    fn open_args(args: &[&str]) -> OpenInvocation {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        parse_open(&args, Path::new("/nonexistent/cwd"))
    }

    #[test]
    fn open_resolves_the_workspace_against_the_cwd_and_picks_the_tab() {
        assert_eq!(
            open_args(&[]),
            OpenInvocation::Open {
                workspace: PathBuf::from("/nonexistent/cwd"),
                tab: Tab::Code,
            }
        );
        assert_eq!(
            open_args(&["--guide", "--workspace", "sub"]),
            OpenInvocation::Open {
                workspace: PathBuf::from("/nonexistent/cwd/sub"),
                tab: Tab::Guide,
            }
        );
        assert_eq!(
            open_args(&["--workspace=/abs"]),
            OpenInvocation::Open {
                workspace: PathBuf::from("/abs"),
                tab: Tab::Code,
            }
        );
        assert_eq!(open_args(&["--workspace"]), OpenInvocation::Usage);
        assert_eq!(
            open_args(&["--workspace", "a", "--workspace", "b"]),
            OpenInvocation::Usage
        );
        assert_eq!(open_args(&["stray"]), OpenInvocation::Usage);
        assert_eq!(open_args(&["-h"]), OpenInvocation::Help);
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "reviu-cli-test-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    struct NoThreads;

    impl Threads for NoThreads {
        fn for_workspace(&self, _workspace_path: &Path) -> Result<Vec<ThreadInfo>, PortError> {
            Ok(Vec::new())
        }

        fn candidates(
            &self,
            _repo: &Repo,
            _workspace_path: &Path,
        ) -> Result<Vec<ThreadInfo>, PortError> {
            Ok(Vec::new())
        }

        fn send(&self, _thread_id: &str, _message: &str) -> Result<(), PortError> {
            Err(PortError::InvalidData(
                "threads unavailable in tests".into(),
            ))
        }

        fn start(
            &self,
            _repo: &Repo,
            _title: &str,
            _message: &str,
        ) -> Result<ThreadInfo, PortError> {
            Err(PortError::InvalidData(
                "threads unavailable in tests".into(),
            ))
        }
    }

    fn ports_with(vcs: Arc<dyn Vcs>, store: &Arc<FsStore>) -> Ports {
        Ports {
            vcs,
            reviews: store.clone() as Arc<dyn ReviewStore>,
            guides: store.clone() as Arc<dyn GuideStore>,
            threads: Arc::new(NoThreads) as Arc<dyn Threads>,
            settings: store.clone() as Arc<dyn SettingsStore>,
            config: Arc::new(crate::project::MemoryConfig::default()),
            launcher: Arc::new(crate::project::MacLauncher),
            vcs_for: Arc::new(crate::repository::PathVcs::default()),
        }
    }

    fn run_cli(args: &[&str], ports: &Ports, cwd: &Path) -> (ExitCode, String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(
            args.iter().map(OsString::from),
            ports,
            cwd,
            Some("thread-1".into()),
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).expect("stdout utf8"),
            String::from_utf8(err).expect("stderr utf8"),
        )
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn jj_available() -> bool {
        Command::new("jj")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn run_git(cwd: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(cwd)
            .env("GIT_AUTHOR_NAME", "Reviu Test")
            .env("GIT_AUTHOR_EMAIL", "reviu@example.test")
            .env("GIT_COMMITTER_NAME", "Reviu Test")
            .env("GIT_COMMITTER_EMAIL", "reviu@example.test")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env_remove("GIT_CONFIG_COUNT")
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git stdout utf8")
    }

    fn init_git_repo(temp: &TempDir) -> PathBuf {
        let root = temp.path().join("repo");
        fs::create_dir_all(&root).expect("create repo");
        run_git(&root, &["init", "-q", "-b", "main"]);
        root
    }

    fn write_file(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write file");
    }

    fn commit_all(root: &Path, message: &str) {
        run_git(root, &["add", "-A"]);
        run_git(root, &["commit", "-q", "-m", message]);
    }

    fn draft_json(code_path: &str, side: &str, start: u32, end: u32, excerpt: &str) -> String {
        format!(
            r#"{{
  "title": "Cambio de prueba",
  "lead": "Una frase para explicar el cambio.",
  "stops": [
    {{
      "id": "parada",
      "area": "Área",
      "title": "Un título",
      "lead": "Una explicación.",
      "changes": [
        {{
          "id": "cambio",
          "title": "Un cambio",
          "body": "Why",
          "code": [
            {{
              "label": "La línea",
              "path": "{code_path}",
              "side": "{side}",
              "start": {start},
              "end": {end},
              "excerpt": "{excerpt}"
            }}
          ]
        }}
      ]
    }}
  ]
}}"#
        )
    }

    fn write_draft(directory: &Path, name: &str, content: &str) -> PathBuf {
        fs::create_dir_all(directory).expect("create draft dir");
        let path = directory.join(name);
        fs::write(&path, content).expect("write draft");
        path
    }

    fn dirty_git_fixture(temp: &TempDir) -> (PathBuf, Arc<FsStore>) {
        let root = init_git_repo(temp);
        write_file(&root, "src/card.ts", "const a = 1;\nconst b = 2;\n");
        commit_all(&root, "base");
        write_file(
            &root,
            "src/card.ts",
            "const a = 1;\nconst b = 3;\nconst c = 4;\n",
        );
        let store = Arc::new(FsStore::new(temp.path().join("data")));
        (root, store)
    }

    fn git_ports(store: &Arc<FsStore>) -> Ports {
        ports_with(Arc::new(GitCli::new()), store)
    }

    #[test]
    fn saves_a_valid_draft_from_a_dirty_git_repository() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "draft.json",
            &draft_json("src/card.ts", "new", 2, 3, "const b = 3;"),
        );
        let repo = GitCli::new().repo(&root).expect("repo");
        let root_text = root.to_str().expect("root");
        let plan = |titles: &[&str]| {
            let args = [
                &["reviu", "guide", "plan", "--workspace", root_text],
                titles,
            ]
            .concat();
            run_cli(&args, &ports, temp.path()).0
        };
        assert_eq!(plan(&["Una parada", " "]), ExitCode::from(2));
        assert_eq!(plan(&["Una parada", "Otra"]), ExitCode::SUCCESS);
        assert_eq!(
            store.plan(&repo, "default").expect("plan"),
            ["Una parada", "Otra"]
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                draft.to_str().expect("draft path"),
                "--workspace",
                root_text,
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stderr: {err}");
        assert!(out.trim().ends_with("guide.json"), "stdout: {out}");
        assert!(store.plan(&repo, "default").expect("plan").is_empty());

        let stored = GuideStore::load(store.as_ref(), &repo, "default")
            .expect("load")
            .expect("stored guide");
        assert_eq!(
            stored.guide.stops[0].changes[0].code[0].excerpt,
            "const b = 3;"
        );
        assert_eq!(stored.source.thread_id.as_deref(), Some("thread-1"));
        assert!(stored.source.generated_at.ends_with('Z'));

        let (show_code, show_out, show_err) = run_cli(
            &[
                "reviu",
                "guide",
                "show",
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(show_code, ExitCode::SUCCESS, "stderr: {show_err}");
        let shown = guide_author::parse_draft(&show_out).expect("shown draft");
        assert_eq!(shown.title, "Cambio de prueba");
    }

    #[test]
    fn saves_a_valid_draft_from_a_jj_workspace() {
        if !jj_available() {
            return;
        }
        let temp = TempDir::new();
        let workspace_root = temp.path();
        let run_jj = |args: &[&str]| {
            let output = Command::new("jj")
                .current_dir(workspace_root)
                .env("HOME", temp.path())
                .args(args)
                .output()
                .expect("run jj");
            assert!(
                output.status.success(),
                "jj {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("jj stdout utf8")
        };
        run_jj(&["git", "init", "repo"]);
        let root = workspace_root.join("repo");
        write_file(&root, "task.txt", "one\ntwo\n");
        run_jj(&["-R", root.to_str().expect("root"), "commit", "-m", "base"]);
        run_jj(&[
            "-R",
            root.to_str().expect("root"),
            "bookmark",
            "create",
            "main",
            "-r",
            "@-",
        ]);
        write_file(&root, "task.txt", "one\ntwo changed\n");
        run_jj(&["-R", root.to_str().expect("root"), "commit", "-m", "task"]);

        let store = Arc::new(FsStore::new(temp.path().join("data")));
        let ports = ports_with(Arc::new(JjCli::new()), &store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "draft.json",
            &draft_json("task.txt", "new", 2, 2, "two changed"),
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                draft.to_str().expect("draft path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stderr: {err}");
        assert!(out.trim().ends_with("guide.json"), "stdout: {out}");
    }

    #[test]
    fn check_reports_a_wrong_line_a_past_end_line_and_several_problems() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "bad.json",
            r#"{
  "title": "Cambio de prueba",
  "lead": "Una frase para explicar el cambio.",
  "stops": [
    {
      "id": "parada",
      "area": "Área",
      "title": "Un título",
      "lead": "Una explicación.",
      "changes": [
        {
          "id": "cambio",
          "title": "Un cambio",
          "body": "Why",
          "code": [
            {
              "label": "La línea",
              "path": "src/card.ts",
              "side": "new",
              "start": 2,
              "end": 2,
              "excerpt": "const b = 999;"
            },
            {
              "label": "El final",
              "path": "src/card.ts",
              "side": "new",
              "start": 2,
              "end": 90,
              "excerpt": "const b = 3;"
            }
          ]
        }
      ]
    }
  ],
  "set_aside": [{ "path": "src/other.ts", "note": "No hace falta leerlo." }]
}"#,
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "check",
                draft.to_str().expect("draft path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::from(1), "stderr: {err}");
        assert!(err.is_empty(), "stderr: {err}");
        let decoded = out.replace("\\\"", "\"").replace("\\\\", "\\");
        assert!(
            decoded.contains("- stops[0] \"parada\" · changes[0].code[0].start:"),
            "{out}"
        );
        assert!(decoded.contains("const b = 3;"), "{out}");
        assert!(decoded.contains("const b = 999;"), "{out}");
        assert!(
            decoded.contains("- stops[0] \"parada\" · changes[0].code[1].end:"),
            "{out}"
        );
        assert!(
            decoded.contains("line 90") || decoded.contains("90"),
            "{out}"
        );
        assert!(decoded.contains("- set_aside[0].path:"), "{out}");
        assert!(decoded.contains("not a changed file"), "{out}");
    }

    #[test]
    fn check_validates_old_side_of_a_renamed_file() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let root = init_git_repo(&temp);
        write_file(&root, "old.txt", "alpha\nbeta\ngamma\n");
        commit_all(&root, "base");
        run_git(&root, &["mv", "old.txt", "new.txt"]);
        write_file(&root, "new.txt", "alpha\nbeta\ngamma\ndelta\n");
        let store = Arc::new(FsStore::new(temp.path().join("data")));
        let ports = git_ports(&store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "rename.json",
            &draft_json("new.txt", "old", 1, 1, "alpha"),
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                draft.to_str().expect("draft path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stdout: {out} stderr: {err}");
        let repo = GitCli::new().repo(&root).expect("repo");
        let stored = GuideStore::load(store.as_ref(), &repo, "default")
            .expect("load")
            .expect("stored guide");
        assert_eq!(stored.guide.stops[0].changes[0].code[0].excerpt, "alpha");
    }

    #[cfg(unix)]
    #[test]
    fn check_and_save_report_all_invalid_image_sources() {
        use std::os::unix::fs::symlink;
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let drafts = temp.path().join("drafts");
        fs::create_dir(&drafts).unwrap();
        fs::write(drafts.join("bad.bmp"), b"bad extension").unwrap();
        fs::File::create(drafts.join("big.png"))
            .unwrap()
            .set_len(8 * 1024 * 1024 + 1)
            .unwrap();
        let outside = temp.path().join("drafts-outside");
        fs::create_dir(&outside).unwrap();
        let image = outside.join("outside.png");
        fs::write(&image, b"outside image").unwrap();
        symlink(&outside, drafts.join("link")).unwrap();
        let draft = write_draft(
            &drafts,
            "draft.json",
            r#"{
          "title": "Title", "lead": "Lead",
          "stops": [{ "id": "stop", "area": "Area", "title": "Stop", "lead": "Lead",
            "visual": { "type": "images", "items": [
              { "label": "Link", "file": "link/outside.png" },
              { "label": "Parent", "file": "../drafts-outside/outside.png" },
              { "label": "Absolute", "file": "__OUTSIDE__" }
            ] },
            "context": { "title": "Context", "body": "Background",
              "visual": { "type": "images", "items": [
                { "label": "Extension", "file": "bad.bmp" },
                { "label": "Size", "file": "big.png" },
                { "label": "Missing", "file": "missing.png" }
              ] }
            },
            "changes": [{ "id": "change", "title": "Change", "body": "Body",
              "code": [{ "label": "Line", "path": "src/card.ts", "start": 2, "end": 2,
                "excerpt": "const b = 3;" }]
            }]
          }]
        }"#
            .replace("__OUTSIDE__", image.to_str().unwrap())
            .as_str(),
        );
        let run = |cmd| {
            run_cli(
                &[
                    "reviu",
                    "guide",
                    cmd,
                    draft.to_str().unwrap(),
                    "--workspace",
                    root.to_str().unwrap(),
                ],
                &ports,
                temp.path(),
            )
        };
        let check = run("check");
        assert_eq!(check, run("save"));
        assert_ne!(check.0, ExitCode::SUCCESS);
        assert_eq!(
            check
                .1
                .matches("outside the draft directory and workspace")
                .count(),
            3,
            "{}",
            check.1
        );
        for file in [
            "link/outside.png",
            "../drafts-outside/outside.png",
            image.to_str().unwrap(),
            "bad.bmp",
            "big.png",
            "missing.png",
        ] {
            assert!(check.1.contains(file), "{} omits {file}", check.1);
        }
    }

    #[test]
    fn image_is_copied_and_reused_after_show_then_save() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let drafts = temp.path().join("drafts");
        fs::create_dir_all(&drafts).expect("drafts");
        fs::write(drafts.join("shot.png"), b"fake png bytes").expect("image");
        let draft = write_draft(
            &drafts,
            "image.json",
            r#"{
  "title": "Cambio de prueba",
  "lead": "Una frase para explicar el cambio.",
  "stops": [
    {
      "id": "parada",
      "area": "Área",
      "title": "Un título",
      "lead": "Una explicación.",
      "visual": { "type": "images", "items": [ { "label": "Captura", "file": "shot.png" } ] },
      "changes": [
        {
          "id": "cambio",
          "title": "Un cambio",
          "body": "Why",
          "code": [
            {
              "label": "La línea",
              "path": "src/card.ts",
              "side": "new",
              "start": 2,
              "end": 2,
              "excerpt": "const b = 3;"
            }
          ]
        }
      ]
    }
  ]
}"#,
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                draft.to_str().expect("draft path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stdout: {out} stderr: {err}");

        let (show_code, shown_json, show_err) = run_cli(
            &[
                "reviu",
                "guide",
                "show",
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(show_code, ExitCode::SUCCESS, "stderr: {show_err}");
        let shown = guide_author::parse_draft(&shown_json).expect("shown draft");
        let stored_name = match shown.stops[0].visual.as_ref().expect("visual") {
            reviu_core::domain::guide::Visual::Images(images) => images.items[0].file.clone(),
            _ => panic!("images visual"),
        };
        assert!(stored_name.ends_with(".png"));
        assert_ne!(stored_name, "shot.png");

        let repo = GitCli::new().repo(&root).expect("repo");
        let images_dir = store.images_dir(&repo, "default");
        assert!(images_dir.join(&stored_name).is_file());

        let other_dir = temp.path().join("elsewhere");
        let reused = write_draft(&other_dir, "shown.json", &shown_json);
        let (again_code, again_out, again_err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                reused.to_str().expect("reused path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(
            again_code,
            ExitCode::SUCCESS,
            "stdout: {again_out} stderr: {again_err}"
        );
        let loaded = GuideStore::load(store.as_ref(), &repo, "default")
            .expect("load")
            .expect("guide");
        let loaded_name = match loaded.guide.stops[0].visual.as_ref().expect("visual") {
            reviu_core::domain::guide::Visual::Images(images) => images.items[0].file.clone(),
            _ => panic!("images visual"),
        };
        assert_eq!(loaded_name, stored_name);
    }

    #[test]
    fn failed_save_keeps_the_previous_guide() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let good = write_draft(
            &temp.path().join("drafts"),
            "good.json",
            &draft_json("src/card.ts", "new", 2, 2, "const b = 3;"),
        );
        let (code, _, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                good.to_str().expect("good path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stderr: {err}");
        let repo = GitCli::new().repo(&root).expect("repo");
        let before = GuideStore::load(store.as_ref(), &repo, "default")
            .expect("load")
            .expect("guide");
        let bad = write_draft(
            &temp.path().join("drafts"),
            "bad.json",
            &draft_json("src/card.ts", "new", 2, 2, "no existe"),
        );
        let (bad_code, bad_out, _) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                bad.to_str().expect("bad path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(bad_code, ExitCode::from(1));
        assert!(bad_out.contains("- stops[0]"), "{bad_out}");
        let after = GuideStore::load(store.as_ref(), &repo, "default")
            .expect("load")
            .expect("guide");
        assert_eq!(after, before);
    }

    #[test]
    fn workspace_is_resolved_from_a_subdirectory_and_missing_is_an_error() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "draft.json",
            &draft_json("src/card.ts", "new", 2, 2, "const b = 3;"),
        );
        let nested = root.join("nested").join("deep");
        fs::create_dir_all(&nested).expect("nested");
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "check",
                draft.to_str().expect("draft path"),
            ],
            &ports,
            &nested,
        );
        assert_eq!(code, ExitCode::SUCCESS, "stdout: {out} stderr: {err}");
        assert_eq!(out.trim(), "ok");

        let outside = temp.path().join("outside");
        fs::create_dir_all(&outside).expect("outside");
        let (missing_code, _, missing_err) = run_cli(
            &[
                "reviu",
                "guide",
                "show",
                "--workspace",
                outside.to_str().expect("outside"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(missing_code, ExitCode::from(1));
        assert!(missing_err.contains("not a repository"), "{missing_err}");
    }

    #[test]
    fn brief_has_rules_files_and_the_stale_current_guide() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let repo = GitCli::new().repo(&root).expect("repo");
        let settings = Settings {
            guide_rules: "Regla general del revisor.".to_string(),
            ..Settings::default()
        };
        SettingsStore::save(store.as_ref(), &settings).expect("settings");
        SettingsStore::save_guide_rules(store.as_ref(), &repo, "Regla propia del repositorio.")
            .expect("rules");
        let ports = git_ports(&store);
        let draft = write_draft(
            &temp.path().join("drafts"),
            "draft.json",
            &draft_json("src/card.ts", "new", 2, 2, "const b = 3;"),
        );
        let (code, _, err) = run_cli(
            &[
                "reviu",
                "guide",
                "save",
                draft.to_str().expect("draft path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::SUCCESS, "stderr: {err}");
        write_file(
            &root,
            "src/card.ts",
            "const a = 1;\nconst b = 3;\nconst c = 4;\nconst d = 5;\n",
        );
        let (brief_code, brief_out, brief_err) = run_cli(
            &[
                "reviu",
                "guide",
                "brief",
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(brief_code, ExitCode::SUCCESS, "stderr: {brief_err}");
        assert!(brief_out.contains("## The reviewer's rules"), "{brief_out}");
        assert!(
            brief_out.contains("Regla general del revisor."),
            "{brief_out}"
        );
        assert!(
            brief_out.contains("Regla propia del repositorio."),
            "{brief_out}"
        );
        assert!(brief_out.contains("win when they conflict"), "{brief_out}");
        assert!(brief_out.contains("## This change"), "{brief_out}");
        assert!(brief_out.contains("- src/card.ts +"), "{brief_out}");
        assert!(brief_out.contains("## The current guide"), "{brief_out}");
        assert!(brief_out.contains("stale"), "{brief_out}");
        assert!(brief_out.contains("- parada: Un título"), "{brief_out}");
        assert!(brief_out.contains("show --workspace"), "{brief_out}");
    }

    #[test]
    fn show_without_a_guide_and_invalid_json_explain_the_problem() {
        if !git_available() {
            return;
        }
        let temp = TempDir::new();
        let (root, store) = dirty_git_fixture(&temp);
        let ports = git_ports(&store);
        let (show_code, show_out, show_err) = run_cli(
            &[
                "reviu",
                "guide",
                "show",
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(show_code, ExitCode::from(1));
        assert!(show_out.is_empty());
        assert!(show_err.contains("no guide"), "{show_err}");

        let broken = write_draft(
            &temp.path().join("drafts"),
            "broken.json",
            "{\n  \"title\":",
        );
        let (code, out, err) = run_cli(
            &[
                "reviu",
                "guide",
                "check",
                broken.to_str().expect("broken path"),
                "--workspace",
                root.to_str().expect("root"),
            ],
            &ports,
            temp.path(),
        );
        assert_eq!(code, ExitCode::from(1));
        assert!(out.is_empty());
        assert!(err.contains(":2:"), "stderr: {err}");
        assert!(err.contains("column"), "stderr: {err}");
    }

    #[test]
    fn usage_errors_exit_two_and_help_exits_zero() {
        let temp = TempDir::new();
        let store = Arc::new(FsStore::new(temp.path().join("data")));
        let ports = git_ports(&store);
        for args in [
            vec!["reviu", "guide"],
            vec!["reviu", "guide", "unknown"],
            vec!["reviu", "guide", "check"],
            vec!["reviu", "guide", "check", "a.json", "b.json"],
            vec!["reviu", "guide", "check", "a.json", "--workspace"],
            vec!["reviu", "guide", "brief", "--nope"],
        ] {
            let (code, out, err) = run_cli(&args, &ports, temp.path());
            assert_eq!(code, ExitCode::from(2), "args: {args:?}");
            assert!(out.is_empty(), "args: {args:?}");
            assert!(err.contains("Usage:"), "args: {args:?} stderr: {err}");
        }
        for args in [
            vec!["reviu", "guide", "--help"],
            vec!["reviu", "guide", "-h"],
            vec!["reviu", "guide", "save", "--help"],
        ] {
            let (code, out, err) = run_cli(&args, &ports, temp.path());
            assert_eq!(code, ExitCode::SUCCESS, "args: {args:?}");
            assert!(out.contains("Usage:"), "args: {args:?}");
            assert!(err.is_empty(), "args: {args:?} stderr: {err}");
        }
    }

    #[test]
    fn workspace_directory_resolves_the_workspace_option_against_cwd() {
        let args: Vec<OsString> = [
            "reviu",
            "guide",
            "check",
            "draft.json",
            "--workspace",
            "sub/dir",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            workspace_directory(&args, Path::new("/base")),
            PathBuf::from("/base/sub/dir")
        );
        let absolute: Vec<OsString> = ["reviu", "guide", "show", "--workspace=/other/ws"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            workspace_directory(&absolute, Path::new("/base")),
            PathBuf::from("/other/ws")
        );
        let default: Vec<OsString> = ["reviu", "guide", "brief"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            workspace_directory(&default, Path::new("/base")),
            PathBuf::from("/base")
        );
        let window: Vec<OsString> = ["reviu", "something"].iter().map(OsString::from).collect();
        assert_eq!(
            workspace_directory(&window, Path::new("/base")),
            PathBuf::from("/base")
        );
    }

    #[test]
    fn guide_command_uses_reviu_only_when_path_finds_the_same_executable() {
        let temp = TempDir::new();
        let bin = temp.path().join("bin");
        let other = temp.path().join("other");
        fs::create_dir_all(&bin).expect("bin");
        fs::create_dir_all(&other).expect("other");
        let exe = bin.join(format!("reviu{}", std::env::consts::EXE_SUFFIX));
        let other_exe = other.join(format!("reviu{}", std::env::consts::EXE_SUFFIX));
        fs::write(&exe, b"one").expect("exe");
        fs::write(&other_exe, b"two").expect("other exe");

        let single = OsString::from(bin.as_os_str());
        assert_eq!(guide_command(&exe, Some(single.as_os_str())), "reviu guide");
        let none: Option<&OsStr> = None;
        assert_eq!(
            guide_command(&exe, none),
            format!("{} guide", exe.display())
        );
        let differing = OsString::from(other.as_os_str());
        assert_eq!(
            guide_command(&exe, Some(differing.as_os_str())),
            format!("{} guide", exe.display())
        );
        let both = std::env::join_paths([other.as_os_str(), bin.as_os_str()]).expect("join");
        assert_eq!(
            guide_command(&exe, Some(both.as_os_str())),
            format!("{} guide", exe.display())
        );
    }

    #[test]
    fn rfc3339_formats_utc_timestamps() {
        assert_ne!(
            rfc3339(UNIX_EPOCH),
            rfc3339(UNIX_EPOCH + std::time::Duration::from_nanos(1))
        );
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(1_709_164_800)),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(1_765_828_800)),
            "2025-12-15T20:00:00Z"
        );
    }
}
