//! Runs a provider's tool once, for one answer.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;
use std::pin::pin;
use std::time::Duration;

use anyhow::Context as _;
use async_process::{Command, Stdio};
use futures::AsyncWriteExt as _;
use futures::future::{Either, join, select};
use hermit_base::private_path;

use crate::provider::{Model, Models, Output};
use crate::{Error, Provider, Request};

/// How long a tool may take. A sentence takes seconds; some pages of text take
/// a minute or more.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(180);

/// How long a tool may take to list its models, which it knows by itself.
pub(crate) const LIST_TIMEOUT: Duration = Duration::from_secs(10);

/// Has the `program` of `provider` answer `request`, with the model with the id
/// `model` if there is one, unless `timeout` is over
/// first. Dropping the future stops the program.
pub(crate) async fn ask(
    provider: Provider,
    program: &Path,
    model: Option<&str>,
    request: &Request,
    timeout: impl Future<Output = ()>,
) -> Result<String, Error> {
    let not_started = |error: anyhow::Error| {
        tracing::warn!("could not start {}: {error:#}", provider.tool());
        Error::NotStarted(provider)
    };

    // Only the user can read it. Removed again when dropped.
    let folder = tempfile::Builder::new()
        .prefix("hermit-ai-")
        .tempdir()
        .context("making a folder for it")
        .map_err(not_started)?;
    // Not an argument, which other users of the computer could read, and
    // which on Windows could not have line breaks for a `.cmd`.
    let instructions = folder.path().join("instructions.md");
    fs::write(&instructions, request.instructions())
        .context("writing its instructions")
        .map_err(not_started)?;

    let mut command = Command::new(program);
    command
        .args(provider.arguments(&instructions, model))
        .current_dir(folder.path());
    if let Some(path) = path_with_folder_of(program) {
        command.env("PATH", path);
    }
    match run(command, request.text(), timeout).await {
        Ok(Some(output)) => provider.answer(&output),
        Ok(None) => Err(Error::TimedOut(provider)),
        Err(error) => Err(not_started(
            anyhow::Error::new(error).context(private_path(program).to_string()),
        )),
    }
}

/// The models of `provider` to choose from, as its `program` lists them. Only
/// those known without it when it does not, or when `timeout` is over first.
pub(crate) async fn models(
    provider: Provider,
    program: Option<&Path>,
    timeout: impl Future<Output = ()>,
) -> Vec<Model> {
    let (arguments, read) = match provider.models() {
        Models::Fixed(models) => return models,
        Models::Listed { arguments, read } => (arguments, read),
    };
    let Some(program) = program else {
        return Vec::new();
    };
    let mut command = Command::new(program);
    // Not where Hermit happened to be started, whose settings the tool may read.
    command.args(arguments).current_dir(env::temp_dir());
    if let Some(path) = path_with_folder_of(program) {
        command.env("PATH", path);
    }
    match run(command, "", timeout).await {
        Ok(Some(output)) => read(&output),
        Ok(None) => {
            tracing::warn!("{} took too long to list its models", provider.tool());
            Vec::new()
        }
        Err(error) => {
            tracing::warn!("could not start {}: {error}", provider.tool());
            Vec::new()
        }
    }
}

/// `PATH` with the folder of `program` in front: one installed with npm needs
/// the Node.js beside it, which an app started by the desktop does not have in
/// its `PATH`.
fn path_with_folder_of(program: &Path) -> Option<OsString> {
    let path = env::var_os("PATH").unwrap_or_default();
    let folders = program
        .parent()
        .map(Path::to_owned)
        .into_iter()
        .chain(env::split_paths(&path));
    env::join_paths(folders).ok()
}

/// Runs `command` with `input` to read, and returns what it printed, or `None`
/// when `timeout` was over first.
async fn run(
    mut command: Command,
    input: &str,
    timeout: impl Future<Output = ()>,
) -> io::Result<Option<Output>> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    {
        use async_process::windows::CommandExt as _;

        /// `CREATE_NO_WINDOW`: a console program started by an app would
        /// otherwise open a console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let stdin = child.stdin.take();
    let write = async move {
        if let Some(mut stdin) = stdin {
            // Fails when the program stops before it has read everything, and
            // then says why itself. Dropping it is the end of the input.
            stdin.write_all(input.as_bytes()).await.ok();
        }
    };
    // Together, because a program may print before it has read everything.
    let finished = pin!(join(write, child.output()));
    match select(finished, pin!(timeout)).await {
        Either::Left((((), output), _)) => {
            let output = output?;
            Ok(Some(Output {
                succeeded: output.status.success(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }))
        }
        Either::Right(((), _)) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;
    use std::path::Path;

    use futures::executor::block_on;

    use super::{ask, models};
    use crate::{Error, Provider, Request, Settings, program};

    #[test]
    fn a_program_that_is_not_there_is_not_started() {
        let request = Request::new("Correct it.", "helo");
        let program = Path::new("hermit-test-missing/claude");
        assert_eq!(
            block_on(ask(Provider::Claude, program, None, &request, pending())),
            Err(Error::NotStarted(Provider::Claude))
        );
    }

    /// Asks the tools installed on this computer, on the user's plan. Run it
    /// after changing what they are run with:
    /// `cargo test -p hermit-ai -- --ignored`
    #[test]
    #[ignore = "asks the installed tools, which takes from the user's plan"]
    fn the_installed_tools_answer() {
        for &provider in Provider::ALL {
            let program = program::locate(provider, &Settings::default())
                .unwrap_or_else(|| panic!("{} is not installed", provider.tool()));
            let models = block_on(models(provider, Some(&program), pending()));
            assert!(!models.is_empty(), "{provider:?} lists no models");
            let request = Request::new(
                "Repeat the user's text, in capitals.\nReply with nothing else.",
                "Hermit “ß”\n\n  $HOME `ls`",
            );
            let answer = block_on(ask(provider, &program, None, &request, pending())).unwrap();
            assert!(answer.starts_with("HERMIT"), "{provider:?}: {answer}");
            assert!(answer.ends_with("$HOME `LS`"), "{provider:?}: {answer}");
        }
    }

    #[cfg(unix)]
    mod run {
        use std::future::ready;
        use std::thread;
        use std::time::{Duration, Instant};

        use async_process::Command;

        use super::super::{Output, run};
        use super::{block_on, pending};

        fn shell(script: &str) -> Command {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            command
        }

        fn finish(script: &str, input: &str) -> Output {
            block_on(run(shell(script), input, pending()))
                .unwrap()
                .unwrap()
        }

        #[test]
        fn the_program_reads_the_text_and_is_heard() {
            // More than a pipe holds, both ways.
            let text = "0123456789".repeat(50_000);
            let output = finish("cat; echo oops >&2", &text);
            assert!(output.succeeded);
            assert_eq!(output.stdout, text);
            assert_eq!(output.stderr, "oops\n");
        }

        #[test]
        fn a_program_that_reads_nothing_is_heard_too() {
            let output = finish("echo no; exit 3", &"x".repeat(500_000));
            assert!(!output.succeeded);
            assert_eq!(output.stdout, "no\n");
        }

        #[test]
        fn a_program_that_takes_too_long_is_stopped() {
            let dir = hermit_base::storage::TestDir::new("ai-timeout");
            let file = dir.file("ran");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let script = format!("sleep 1; touch '{}'", file.display());

            let started = Instant::now();
            assert!(
                block_on(run(shell(&script), "", ready(())))
                    .unwrap()
                    .is_none()
            );
            assert!(started.elapsed() < Duration::from_secs(1));
            // Had it lived on, it would have made the file by now.
            thread::sleep(Duration::from_millis(1_500));
            assert!(!file.exists());
        }
    }
}
