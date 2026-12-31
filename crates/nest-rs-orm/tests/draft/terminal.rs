//! [`Terminal`] — a test of this binary run on a terminal of its own, and what is typed there.

use std::io::{Read as _, Write as _};
use std::process::{Child, ChildStdin, ChildStdout};

use crate::child::{MARKER, Migrate};

pub(crate) struct Terminal {
    script: Child,
    keys: Option<ChildStdin>,
    screen: ChildStdout,
    printed: Vec<u8>,
    /// How much of it was waited for already.
    read: usize,
}

impl Terminal {
    /// `test`, given the variables of `process`, on a terminal `script` makes, a shell reading
    /// `elsewhere` after it.
    pub(crate) fn open(process: &Migrate, test: &str, elsewhere: &str) -> Self {
        let binary = std::env::current_exe().expect("the test binary");
        let line = format!(
            "'{}' --exact {test} --nocapture {elsewhere}",
            binary.display()
        );
        // Ended where the test and the command wait for each other.
        let mut script = process.command("timeout");
        script
            .args(["120", "script", "-qec", &line, "/dev/null"])
            .env("SHELL", "/bin/sh");
        let mut script = script.spawn().expect("`script` runs");
        Self {
            keys: script.stdin.take(),
            screen: script.stdout.take().expect("its output"),
            script,
            printed: Vec::new(),
            read: 0,
        }
    }

    /// Type `keys` once `prompt` is printed after the last one.
    #[track_caller]
    pub(crate) fn types(&mut self, prompt: &str, keys: &str) {
        self.waits_for(prompt);
        let mut open = self.keys.as_ref().expect("its input");
        open.write_all(keys.as_bytes()).expect("typed");
    }

    /// End its input once `prompt` is printed after the last one.
    #[track_caller]
    pub(crate) fn closes(&mut self, prompt: &str) {
        self.waits_for(prompt);
        self.keys = None;
    }

    #[track_caller]
    fn waits_for(&mut self, prompt: &str) {
        loop {
            let printed = String::from_utf8_lossy(&self.printed[self.read..]);
            if printed.contains(prompt) {
                self.read = self.printed.len();
                return;
            }
            let mut byte = [0];
            let read = self.screen.read(&mut byte).expect("its output");
            assert_ne!(read, 0, "{prompt:?} is not in {printed}");
            self.printed.extend(byte);
        }
    }

    /// All the command printed, what was typed included, once it exited with `code`: no key is typed
    /// for it, and its input is as it was left.
    #[track_caller]
    pub(crate) fn exits(mut self, code: i32) -> String {
        self.screen
            .read_to_end(&mut self.printed)
            .expect("its output");
        let exited = self.script.wait().expect("its status").code();
        let printed = String::from_utf8_lossy(&self.printed).replace("\r\n", "\n");
        assert_eq!(exited, Some(code), "{printed}");
        let (_, printed) = printed.split_once(&format!("{MARKER}\n")).expect(&printed);
        printed.to_owned()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.script.kill();
        let _ = self.script.wait();
    }
}
