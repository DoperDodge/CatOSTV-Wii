//! Home's background from a picture of one's own (Files → options of a
//! picture). CatosTV keeps a copy: the picture itself may be on a stick, and
//! is never touched.

use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The key in [`crate::prefs::HOME_BACKGROUNDS`].
pub const KEY: &str = "own";

/// Where the copy is.
pub fn path(home: &Path) -> PathBuf {
    home.join(".local/share/catostv/home-background.jpg")
}

/// The middle of the picture in a TV's shape, at most as fine as 4K. What
/// phones write into a picture (where and when) does not come along.
fn convert(from: &Path, to: &Path) -> Cmd {
    const SHAPE: &str = "crop='min(iw,ih*16/9)':'min(ih,iw*9/16)',scale='min(3840,iw)':-2";
    Cmd::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        // (`file:`: a name with a colon is no address.)
        .args([format!("file:{}", from.display())])
        .args(["-map_metadata", "-1", "-frames:v", "1", "-vf", SHAPE])
        .args(["-q:v", "2", "-f", "mjpeg"])
        .args([format!("file:{}", to.display())])
        .timeout(Duration::from_secs(60))
}

/// Make the picture `from` the one behind Home.
pub fn take(r: &mut dyn Runner, from: &Path, home: &Path) -> Result<()> {
    let to = path(home);
    let new = to.with_extension("new");
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let made = r.run_ok(&convert(from, &new)).and_then(|_| {
        match std::fs::metadata(&new).is_ok_and(|m| m.len() > 0) {
            true => Ok(std::fs::rename(&new, &to)?),
            false => Err(Error::msg("no picture came out of it")),
        }
    });
    if made.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Output;
    use crate::testutil::TempDir;

    /// Writes what it is told to, as ffmpeg does.
    struct Writes(&'static str, bool);

    impl Runner for Writes {
        fn run(&mut self, cmd: &Cmd) -> Result<Output> {
            let to = cmd.args.last().unwrap().strip_prefix("file:").unwrap();
            std::fs::write(to, self.0).unwrap();
            let mut out = Output::ok("");
            out.code = Some(i32::from(!self.1));
            Ok(out)
        }
    }

    #[test]
    fn a_picture_is_copied_and_a_bad_one_changes_nothing() {
        let home = TempDir::new("own-picture");
        let from = Path::new("/run/media/catostv/STICK/a: cat.webp");
        take(&mut Writes("one", true), from, home.path()).unwrap();
        let now = || std::fs::read_to_string(path(home.path())).unwrap();
        assert_eq!(now(), "one");
        // Nothing readable in it; or the disk is full in the middle of it.
        assert!(take(&mut Writes("", true), from, home.path()).is_err());
        assert!(take(&mut Writes("hal", false), from, home.path()).is_err());
        assert_eq!(now(), "one");
        let folder = path(home.path());
        let left = std::fs::read_dir(folder.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1, "no half copy stays");
    }

    #[test]
    fn a_name_is_never_an_option_or_an_address() {
        let cmd = convert(Path::new("/home/catostv/-i http://x.jpg"), Path::new("/o"));
        let at = cmd.args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(cmd.args[at + 1], "file:/home/catostv/-i http://x.jpg");
        assert!(cmd.args.windows(2).any(|a| a == ["-map_metadata", "-1"]));
    }
}
