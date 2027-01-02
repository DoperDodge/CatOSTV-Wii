//! Two versions of the system on one disk, and the swap of the two
//! (docs/UPDATES.md). `catostv-versions` runs this: in the start-up image,
//! to put the version in place that the boot menu's entry names, and for the
//! updater, to put a new version together next to the running one.
//!
//! The one that isn't running waits in the [`STORE`]:
//!
//! ```text
//! running            the name of the version that is in place
//! switching          "FROM TO" while a swap is under way
//! NAME/version       "1.0.3.21-wii.2", for people
//! NAME/good          it has run properly
//! NAME/etc.base      /etc as it was when its turn began (only while in place)
//! NAME/usr opt pacman etc    its parts, while it is not in place
//! NAME/home/…        the files it brings for the TV's home, likewise
//! NAME/added/…       empty ones: not there before the other version came
//! NAME/settled       the set-up of its turn is done (system-update)
//! ```
//!
//! A part is either in its place or in the store. So where it is says how far
//! a swap has got, and one that was cut off goes on, in either direction.

use crate::error::{Result, ResultExt};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, chown, lchown, symlink};
use std::path::{Path, PathBuf};

/// Where versions wait, below the root of the system.
pub const STORE: &str = "var/lib/catostv/versions";
/// The kernel parameter that names the wanted version.
pub const PARAMETER: &str = "catostv.version=";

/// What a version consists of: the name in the store, and the place.
/// `/etc` comes last: what was changed there goes along before the swap.
pub const PARTS: [(&str, &str); 4] = [
    ("usr", "usr"),
    ("opt", "opt"),
    ("pacman", "var/lib/pacman"),
    ("etc", "etc"),
];

/// In `/etc`, but made by programs from other files: it stays with its
/// version.
const GENERATED: &[&str] = &[
    ".updated",
    "ld.so.cache",
    "udev/hwdb.bin",
    "dconf/db",
    "ca-certificates/extracted",
    "ssl/certs",
    "pacman.d",
    "mkinitcpio.d",
];

/// Merged line by line: a new version may add system accounts.
const ACCOUNTS: &[&str] = &["passwd", "group", "shadow", "gshadow", "subuid", "subgid"];

/// A name that is safe as a directory and on the kernel's command line.
pub fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The version the boot menu's entry asks for.
pub fn wanted(cmdline: &str) -> Option<&str> {
    cmdline
        .split_whitespace()
        .filter_map(|w| w.strip_prefix(PARAMETER))
        .next_back()
        .filter(|n| is_name(n))
}

// ---- the disk ------------------------------------------------------------

#[cfg(test)]
thread_local! {
    /// How many changes the disk takes before the power goes.
    static POWER: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// Called before every change to the disk.
fn change() -> io::Result<()> {
    #[cfg(test)]
    POWER.with(|p| match p.get() {
        0 => Err(io::Error::other("the power is gone")),
        usize::MAX => Ok(()),
        n => {
            p.set(n - 1);
            Ok(())
        }
    })?;
    Ok(())
}

fn look(p: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn there(p: &Path) -> io::Result<bool> {
    Ok(look(p)?.is_some())
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    change()?;
    fs::rename(from, to)
}

fn remove(p: &Path) -> io::Result<()> {
    change()?;
    match look(p)? {
        None => Ok(()),
        Some(m) if m.is_dir() => fs::remove_dir_all(p),
        Some(_) => fs::remove_file(p),
    }
}

/// A short text, either the old one or the new one whatever happens.
fn write(p: &Path, text: &str) -> io::Result<()> {
    let new = beside(p);
    change()?;
    let mut f = fs::File::create(&new)?;
    io::Write::write_all(&mut f, text.as_bytes())?;
    if !cfg!(test) {
        f.sync_all()?;
    }
    rename(&new, p)
}

fn read(p: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(p) {
        Ok(s) => Ok(Some(s.trim().to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `NAME.catostv-new`, in the same directory.
fn beside(p: &Path) -> PathBuf {
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".catostv-new");
    p.with_file_name(name)
}

/// Everything written so far is on the disk afterwards.
fn sync(root: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn syncfs(fd: i32) -> i32;
    }
    if cfg!(test) {
        return Ok(()); // Hundreds of swaps, and no power to lose.
    }
    let dir = fs::File::open(root)?;
    // SAFETY: a file descriptor that is open for the whole call.
    if unsafe { syncfs(dir.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn entries(dir: &Path) -> io::Result<BTreeSet<std::ffi::OsString>> {
    match fs::read_dir(dir) {
        Ok(d) => d.map(|e| e.map(|e| e.file_name())).collect(),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(BTreeSet::new())
        }
        Err(e) => Err(e),
    }
}

/// Owner, rights and time like `m`.
fn dress(p: &Path, m: &Metadata) -> io::Result<()> {
    chown(p, Some(m.uid()), Some(m.gid()))?;
    fs::set_permissions(p, fs::Permissions::from_mode(m.mode() & 0o7777))?;
    let times = fs::FileTimes::new()
        .set_accessed(m.accessed()?)
        .set_modified(m.modified()?);
    fs::File::open(p)?.set_times(times)
}

/// Copy a file or a link, with owner, rights and time. Whatever is at `to`
/// is replaced in one step.
fn copy_one(from: &Path, m: &Metadata, to: &Path) -> io::Result<()> {
    let new = beside(to);
    change()?;
    if there(&new)? {
        fs::remove_file(&new)?;
    }
    if m.is_symlink() {
        symlink(fs::read_link(from)?, &new)?;
        lchown(&new, Some(m.uid()), Some(m.gid()))?;
    } else if m.is_file() {
        fs::copy(from, &new)?;
        dress(&new, m)?;
    } else {
        return Ok(()); // Sockets and the like are made anew by their programs.
    }
    rename(&new, to)
}

fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(from)?;
    if !m.is_dir() {
        return copy_one(from, &m, to);
    }
    change()?;
    fs::create_dir_all(to)?;
    for name in entries(from)? {
        copy_all(&from.join(&name), &to.join(&name))?;
    }
    dress(to, &m)
}

// ---- what was changed in /etc --------------------------------------------

/// The same kind of thing, with the same content, owner and rights.
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (Some(x), Some(y)) = (look(a)?, look(b)?) else {
        return Ok(!there(a)? && !there(b)?);
    };
    if x.file_type() != y.file_type() || x.uid() != y.uid() || x.gid() != y.gid() {
        return Ok(false);
    }
    if x.is_symlink() {
        return Ok(fs::read_link(a)? == fs::read_link(b)?);
    }
    if x.mode() != y.mode() {
        return Ok(false);
    }
    Ok(!x.is_file() || (x.len() == y.len() && fs::read(a)? == fs::read(b)?))
}

/// Everything that differs between `base` and `now` was changed while the
/// version ran: do the same to `to`. Returns how many files that were.
pub fn carry_over(base: &Path, now: &Path, to: &Path) -> io::Result<usize> {
    carry(base, now, to, Path::new(""))
}

fn carry(base: &Path, now: &Path, to: &Path, at: &Path) -> io::Result<usize> {
    let mut n = 0;
    let mut names = entries(&base.join(at))?;
    names.extend(entries(&now.join(at))?);
    for name in names {
        let at = at.join(&name);
        if GENERATED.iter().any(|g| at == Path::new(g)) {
            continue;
        }
        let (b, c, t) = (base.join(&at), now.join(&at), to.join(&at));
        let (was, is) = (look(&b)?, look(&c)?);
        let was_dir = was.as_ref().is_some_and(Metadata::is_dir);
        let is_dir = is.as_ref().is_some_and(Metadata::is_dir);
        if was_dir || is_dir {
            if let (true, Some(m)) = (is_dir, &is) {
                if look(&t)?.is_some_and(|m| !m.is_dir()) {
                    remove(&t)?;
                }
                if !there(&t)? && !was_dir {
                    change()?;
                    fs::create_dir_all(&t)?;
                }
                if there(&t)? && (!was_dir || !same(&b, &c)?) {
                    dress(&t, m)?;
                }
            }
            n += carry(base, now, to, &at)?;
            if was_dir && !is_dir {
                // Gone: what the new version has in it stays.
                if entries(&t)?.is_empty() && there(&t)? {
                    remove(&t)?;
                }
                if let Some(m) = &is {
                    copy_one(&c, m, &t)?;
                    n += 1;
                }
            }
            continue;
        }
        if same(&b, &c)? || same(&c, &t)? {
            continue;
        }
        n += 1;
        match is {
            None if same(&b, &t)? => remove(&t)?,
            // The new version changed a file that was deleted here.
            None => n -= 1,
            Some(_) if ACCOUNTS.iter().any(|a| at == Path::new(a)) && there(&t)? => {
                let text = |p: &Path| read(p).map(Option::unwrap_or_default);
                let all = merge_accounts(&text(&b)?, &text(&c)?, &text(&t)?);
                let m = fs::symlink_metadata(&t)?;
                let new = beside(&t);
                write(&new, &all)?;
                dress(&new, &m)?;
                rename(&new, &t)?;
            }
            Some(m) => {
                if let Some(dir) = t.parent()
                    && !there(dir)?
                {
                    change()?;
                    fs::create_dir_all(dir)?;
                }
                copy_one(&c, &m, &t)?;
            }
        }
    }
    Ok(n)
}

/// `now` and `new` both grew out of `base`: one line for each account, the
/// one that was changed. Changed in both: the one of `now`.
fn merge_accounts(base: &str, now: &str, new: &str) -> String {
    fn lines(s: &str) -> BTreeMap<&str, &str> {
        let name = |l: &str| l.find(':').unwrap_or(l.len());
        s.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| (&l[..name(l)], l))
            .collect()
    }
    let (b, c, n) = (lines(base), lines(now), lines(new));
    let mut out = String::new();
    let mut add = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    for line in now.lines() {
        let name = line.split(':').next().unwrap_or(line);
        match (b.get(name), n.get(name)) {
            (Some(was), Some(new)) if *was == line => add(new),
            (Some(was), None) if *was == line => {} // The new version took it away.
            _ if line.trim().is_empty() => {}
            _ => add(line),
        }
    }
    for line in new.lines() {
        let name = line.split(':').next().unwrap_or(line);
        if !line.trim().is_empty() && !c.contains_key(name) && !b.contains_key(name) {
            add(line);
        }
    }
    out
}

// ---- the swap ------------------------------------------------------------

/// Whether the system in `root` has the modules of this kernel. Without them
/// it has no graphics, no network and no remotes.
pub fn fits_kernel(root: &Path, release: &str) -> bool {
    root.join("usr/lib/modules").join(release.trim()).is_dir()
}

/// Whether the boot menu counts this start, as it does until a version has
/// proven itself (the variable is systemd-boot's).
pub fn on_trial(efivars: &Path) -> bool {
    efivars
        .join("LoaderBootCountPath-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f")
        .exists()
}

/// Put `wanted` in place. `false`: it was there already.
///
/// Can be interrupted anywhere. Called again, it goes on, or back if the
/// other version is wanted by then.
pub fn switch(root: &Path, wanted: &str) -> Result<bool> {
    let store = root.join(STORE);
    let (from, to) = match read(&store.join("switching"))? {
        Some(both) => match both.split_once(' ') {
            Some((from, to)) if to == wanted => (from.to_string(), to.to_string()),
            Some((from, to)) if from == wanted => (to.to_string(), from.to_string()),
            _ => crate::bail!("another swap isn't finished: {both}"),
        },
        None => match read(&store.join("running"))? {
            Some(now) if now == wanted => return Ok(false),
            Some(now) => (now, wanted.to_string()),
            None => crate::bail!("nothing says which version is in place"),
        },
    };
    if !is_name(&from) || !is_name(&to) {
        crate::bail!("odd names: {from:?}, {to:?}");
    }
    let (old, new) = (store.join(&from), store.join(&to));
    if !new.is_dir() {
        crate::bail!("version {to} isn't on this disk");
    }
    swap(root, &store, (&from, &old), (&to, &new))
        .context(format!("putting version {to} in place of {from}"))?;
    Ok(true)
}

fn swap(
    root: &Path,
    store: &Path,
    (from, old): (&str, &Path),
    (to, new): (&str, &Path),
) -> io::Result<()> {
    // Renaming works only within one file system.
    let disk = fs::metadata(store)?.dev();
    for (part, place) in PARTS {
        for p in [root.join(place), new.join(part)] {
            if look(&p)?.is_some_and(|m| !m.is_dir() || m.dev() != disk) {
                return Err(io::Error::other(format!("{} is elsewhere", p.display())));
            }
        }
    }
    write(&store.join("switching"), &format!("{from} {to}"))?;
    change()?;
    fs::create_dir_all(old)?;

    // What you changed goes along, unless this version never ran properly.
    let base = old.join("etc.base");
    if there(&new.join("etc"))? && there(&old.join("good"))? && there(&base)? {
        carry_over(&base, &root.join("etc"), &new.join("etc"))?;
        sync(root)?;
    }
    for (part, place) in PARTS {
        trade(&new.join(part), &root.join(place), &old.join(part))?;
    }
    for file in files_below(&new.join("home"))? {
        home_file(root, &file, new, old)?;
    }
    // What the other one added to the home leaves with it.
    for file in files_below(&new.join("added"))? {
        let (place, aside) = (root.join(&file), old.join("home").join(&file));
        if in_real_dirs(root, &file, false)? && there(&place)? {
            make_dir_of(&aside)?;
            rename(&place, &aside)?;
        }
        remove(&new.join("added").join(&file))?;
    }

    // Its turn begins.
    remove(&new.join("settled"))?;
    let base = new.join("etc.base");
    if !there(&base)? {
        let half = new.join("etc.base-half");
        remove(&half)?;
        copy_all(&root.join("etc"), &half)?;
        rename(&half, &base)?;
    }
    sync(root)?;
    write(&store.join("running"), to)?;
    remove(&old.join("etc.base"))?;
    remove(&store.join("switching"))?;
    sync(root)
}

/// `new` takes the place, and what was there becomes `old`.
fn trade(new: &Path, place: &Path, old: &Path) -> io::Result<()> {
    if !there(new)? {
        return Ok(()); // It is in its place already.
    }
    if there(place)? {
        rename(place, old)?;
    }
    rename(new, place)
}

/// All files and links below `dir`, as paths relative to it.
fn files_below(dir: &Path) -> io::Result<Vec<PathBuf>> {
    fn walk(dir: &Path, at: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
        for name in entries(&dir.join(at))? {
            let at = at.join(name);
            if fs::symlink_metadata(dir.join(&at))?.is_dir() {
                walk(dir, &at, out)?;
            } else {
                out.push(at);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, Path::new(""), &mut out)?;
    Ok(out)
}

/// The same for one file of the TV's home, and a note if there was none.
fn home_file(root: &Path, file: &Path, new: &Path, old: &Path) -> io::Result<()> {
    if !in_real_dirs(root, file, true)? {
        return Ok(());
    }
    let (place, aside) = (root.join(file), old.join("home").join(file));
    let added = old.join("added").join(file);
    if there(&place)? || there(&aside)? {
        remove(&added)?;
    } else {
        make_dir_of(&added)?;
        write(&added, "")?;
    }
    make_dir_of(&aside)?;
    trade(&new.join("home").join(file), &place, &aside)
}

fn make_dir_of(file: &Path) -> io::Result<()> {
    change()?;
    fs::create_dir_all(file.parent().unwrap_or(file))
}

/// Whether the directories of a file in the home are real ones. They belong
/// to the TV account, so links among them aren't followed. `make` creates
/// those that are missing.
fn in_real_dirs(root: &Path, file: &Path, make: bool) -> io::Result<bool> {
    let mut dir = root.to_path_buf();
    let mut above = fs::metadata(root)?;
    for part in file.parent().into_iter().flatten() {
        dir.push(part);
        match look(&dir)? {
            Some(m) if m.is_dir() => above = m,
            None if make => {
                change()?;
                fs::create_dir(&dir)?;
                dress(&dir, &above)?;
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

// ---- putting a version together ------------------------------------------

/// What an overlay file system left in its upper directory.
pub trait Overlay {
    /// This entry stands for "deleted".
    fn is_gone(&self, m: &Metadata) -> bool {
        m.file_type().is_char_device() && m.rdev() == 0
    }
    /// This directory replaces the one below instead of adding to it.
    fn is_all_new(&self, dir: &Path) -> bool;
    /// Take the overlay's own notes off a file.
    fn clean(&self, p: &Path) -> io::Result<()>;
}

/// The kernel's, with its notes in extended attributes.
pub struct Kernel;

const NOTES: &str = "trusted.overlay.";

impl Overlay for Kernel {
    fn is_all_new(&self, dir: &Path) -> bool {
        attribute::get(dir, "trusted.overlay.opaque").is_some_and(|v| v == b"y")
    }

    fn clean(&self, p: &Path) -> io::Result<()> {
        for name in attribute::list(p)? {
            if name.starts_with(NOTES) {
                attribute::remove(p, &name)?;
            }
        }
        Ok(())
    }
}

/// How files that didn't change get into the new version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unchanged {
    /// As another name of the same file: takes no space.
    Linked,
    /// As files of their own: for `/etc`, where some are written in place.
    Copied,
}

/// `out` = `base` with what the overlay's upper directory `upper` changed.
/// `base` stays as it is, and what is in `upper` moves over.
pub fn build(
    base: &Path,
    upper: &Path,
    out: &Path,
    how: Unchanged,
    overlay: &dyn Overlay,
) -> io::Result<()> {
    layer(Some(base), Some(upper), out, how, overlay)
}

fn layer(
    base: Option<&Path>,
    upper: Option<&Path>,
    out: &Path,
    how: Unchanged,
    overlay: &dyn Overlay,
) -> io::Result<()> {
    let like = fs::symlink_metadata(upper.or(base).unwrap_or(out))?;
    fs::create_dir(out)?;
    let base = base.filter(|_| !upper.is_some_and(|u| overlay.is_all_new(u)));
    let names = |d: Option<&Path>| d.map(entries).transpose().map(Option::unwrap_or_default);
    let (mut below, above) = (names(base)?, names(upper)?);
    for name in above {
        let covered = below.remove(&name);
        let (u, o) = (upper.unwrap_or(out).join(&name), out.join(&name));
        let m = fs::symlink_metadata(&u)?;
        if overlay.is_gone(&m) {
            continue;
        }
        if m.is_dir() {
            let b = base.filter(|_| covered).map(|b| b.join(&name));
            let b = b.filter(|b| fs::symlink_metadata(b).is_ok_and(|m| m.is_dir()));
            layer(b.as_deref(), Some(&u), &o, how, overlay)?;
        } else {
            overlay.clean(&u)?;
            fs::rename(&u, &o)?;
        }
    }
    for name in below {
        let (b, o) = (base.unwrap_or(out).join(&name), out.join(&name));
        let m = fs::symlink_metadata(&b)?;
        if m.is_dir() {
            layer(Some(&b), None, &o, how, overlay)?;
        } else if how == Unchanged::Copied || fs::hard_link(&b, &o).is_err() {
            copy_one(&b, &m, &o)?;
        }
    }
    dress(out, &like)
}

/// Extended attributes, which the standard library doesn't know.
mod attribute {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    unsafe extern "C" {
        fn lgetxattr(p: *const c_char, name: *const c_char, value: *mut c_void, n: usize) -> isize;
        fn llistxattr(p: *const c_char, list: *mut c_char, n: usize) -> isize;
        fn lremovexattr(p: *const c_char, name: *const c_char) -> c_int;
    }

    fn path(p: &Path) -> io::Result<CString> {
        Ok(CString::new(p.as_os_str().as_bytes())?)
    }

    pub fn get(p: &Path, name: &str) -> Option<Vec<u8>> {
        let (p, name) = (path(p).ok()?, CString::new(name).ok()?);
        let mut buf = vec![0u8; 256];
        // SAFETY: both strings end with a zero byte; the buffer's length is given.
        let n = unsafe {
            lgetxattr(
                p.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        buf.truncate(usize::try_from(n).ok()?);
        Some(buf)
    }

    pub fn list(p: &Path) -> io::Result<Vec<String>> {
        let p = path(p)?;
        let mut buf = vec![0u8; 64 * 1024];
        // SAFETY: as above.
        let n = unsafe { llistxattr(p.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        let Ok(n) = usize::try_from(n) else {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(95) => Ok(Vec::new()), // EOPNOTSUPP: this file system has none.
                _ => Err(e),
            };
        };
        Ok(buf[..n]
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect())
    }

    pub fn remove(p: &Path, name: &str) -> io::Result<()> {
        let (p, name) = (path(p)?, CString::new(name)?);
        // SAFETY: both strings end with a zero byte.
        if unsafe { lremovexattr(p.as_ptr(), name.as_ptr()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    /// The disk of a TV with "old" in place and "new" in the store.
    struct Disk(TempDir);

    impl Disk {
        fn new() -> Self {
            let d = TempDir::new("versions");
            for v in ["old", "new"] {
                let at = |part: &str, place: &str| {
                    if v == "old" {
                        place.to_string()
                    } else {
                        format!("{STORE}/new/{part}")
                    }
                };
                for (part, place) in PARTS {
                    d.write(&format!("{}/whose", at(part, place)), v);
                }
                d.write(&format!("{}/bin/tv", at("usr", "usr")), v);
                d.write(
                    &format!("{}/passwd", at("etc", "etc")),
                    "root:x:0\ntv:x:1000\n",
                );
                d.write(&format!("{}/net/home", at("etc", "etc")), "password");
                d.write(&format!("{}/ld.so.cache", at("etc", "etc")), v);
                d.write(&format!("{STORE}/{v}/version"), v);
                let home = if v == "old" {
                    ""
                } else {
                    "var/lib/catostv/versions/new/home/"
                };
                d.write(&format!("{home}home/tv/.config/labwc/rc.xml"), v);
            }
            d.write(&format!("{STORE}/new/etc/accounts.d/new"), "new");
            d.write(
                &format!("{STORE}/new/etc/passwd"),
                "root:x:0\ntv:x:1000\nsystem:x:9\n",
            );
            d.write(
                &format!("{STORE}/new/home/home/tv/.config/mpv/new.conf"),
                "new",
            );
            d.write("home/tv/.config/mpv/own.conf", "mine");
            d.write(&format!("{STORE}/running"), "old\n");
            d.write(&format!("{STORE}/old/good"), "");
            let disk = Self(d);
            copy_all(&disk.at("etc"), &disk.at(&format!("{STORE}/old/etc.base"))).unwrap();
            // Done since then: joined a Wi-Fi network, left another.
            disk.0.write("etc/net/café", "secret");
            fs::remove_file(disk.at("etc/net/home")).unwrap();
            disk
        }

        fn at(&self, p: &str) -> PathBuf {
            self.0.path().join(p)
        }

        fn text(&self, p: &str) -> Option<String> {
            read(&self.at(p)).unwrap()
        }

        fn switch(&self, wanted: &str) -> Result<bool> {
            switch(self.0.path(), wanted)
        }

        /// The same, but the power goes after `n` changes.
        fn switch_cut(&self, wanted: &str, n: usize) -> bool {
            POWER.set(n);
            let r = self.switch(wanted);
            POWER.set(usize::MAX);
            r.is_err()
        }

        /// One version is in place, all of it, and the other in the store.
        fn is_all(&self, version: &str) {
            let other = if version == "old" { "new" } else { "old" };
            for (part, place) in PARTS {
                let here = self.text(&format!("{place}/whose"));
                assert_eq!(here.as_deref(), Some(version), "{place}");
                let there = self.text(&format!("{STORE}/{other}/{part}/whose"));
                assert_eq!(there.as_deref(), Some(other), "{part} in the store");
                assert!(!self.at(&format!("{STORE}/{version}/{part}")).exists());
            }
            let rc = self.text("home/tv/.config/labwc/rc.xml");
            assert_eq!(rc.as_deref(), Some(version));
            let cache = self.text("etc/ld.so.cache");
            assert_eq!(cache.as_deref(), Some(version), "generated files stay");
            assert_eq!(
                self.text(&format!("{STORE}/running")).as_deref(),
                Some(version)
            );
            assert!(!self.at(&format!("{STORE}/switching")).exists());
            assert!(
                self.at(&format!("{STORE}/{version}/etc.base/whose"))
                    .exists()
            );
            assert!(!self.at(&format!("{STORE}/{other}/etc.base")).exists());
            // What only the new one brings for the home comes and goes with it.
            let added = self.at("home/tv/.config/mpv/new.conf").exists();
            assert_eq!(added, version == "new", "{version}'s files in the home");
            // What was changed by hand is there in both.
            assert_eq!(self.text("etc/net/café").as_deref(), Some("secret"));
            assert!(!self.at("etc/net/home").exists());
            assert_eq!(
                self.text("home/tv/.config/mpv/own.conf").as_deref(),
                Some("mine")
            );
        }
    }

    #[test]
    fn the_wanted_version_takes_its_place_and_goes_back() {
        let d = Disk::new();
        assert!(!d.switch("old").unwrap(), "it is there already");
        assert!(d.switch("new").unwrap());
        d.is_all("new");
        assert_eq!(d.text("etc/passwd").unwrap().lines().count(), 3);
        assert_eq!(d.text("etc/accounts.d/new").as_deref(), Some("new"));
        assert_eq!(
            d.text("home/tv/.config/mpv/new.conf").as_deref(),
            Some("new")
        );
        assert!(!d.switch("new").unwrap());

        // It ran properly, and then something was set.
        d.0.write(&format!("{STORE}/new/good"), "");
        d.0.write(&format!("{STORE}/new/settled"), "");
        d.0.write("etc/hostname", "den\n");
        assert!(d.switch("old").unwrap());
        d.is_all("old");
        assert_eq!(d.text("etc/hostname").as_deref(), Some("den"));
        assert!(!d.at("etc/accounts.d").exists());
        assert!(d.switch("new").unwrap());
        d.is_all("new");
        // Its set-up runs again in each turn.
        assert!(!d.at(&format!("{STORE}/new/settled")).exists());
    }

    #[test]
    fn your_own_file_is_never_taken_for_the_versions() {
        let file = "home/tv/.config/mpv/new.conf";
        let mut tried = 0;
        for cut in 0.. {
            let d = Disk::new();
            if !d.switch_cut("new", cut) {
                break;
            }
            if d.at(file).exists() {
                continue;
            }
            // The old version runs once more, and you make one of that name.
            d.0.write(file, "mine");
            tried += 1;
            d.switch("new").unwrap();
            assert_eq!(d.text(file).as_deref(), Some("new"));
            d.switch("old").unwrap();
            assert_eq!(d.text(file).as_deref(), Some("mine"), "after {cut} steps");
            d.switch("new").unwrap();
            assert_eq!(d.text(file).as_deref(), Some("new"));
        }
        assert!(tried > 10);
    }

    #[test]
    fn a_system_fits_only_its_own_kernel() {
        let d = TempDir::new("kernel");
        d.write("usr/lib/modules/7.3.11-arch1-1/modules.dep", "");
        assert!(fits_kernel(d.path(), "7.3.11-arch1-1\n"));
        assert!(!fits_kernel(d.path(), "7.4.0-arch1-1\n"));
    }

    #[test]
    fn nothing_comes_along_from_a_version_that_never_ran() {
        let d = Disk::new();
        d.switch("new").unwrap();
        d.0.write("etc/hostname", "broken\n");
        d.switch("old").unwrap();
        d.is_all("old");
        assert!(!d.at("etc/hostname").exists());
    }

    #[test]
    fn a_power_cut_at_any_step_does_no_harm() {
        let mut steps = 0;
        for cut in 0.. {
            let d = Disk::new();
            if !d.switch_cut("new", cut) {
                break;
            }
            steps = cut;
            d.switch("new").unwrap();
            d.is_all("new");

            // The boot menu chose the old one instead.
            let d = Disk::new();
            assert!(d.switch_cut("new", cut));
            d.switch("old").unwrap();
            d.is_all("old");
            d.switch("new").unwrap();
            d.is_all("new");
        }
        assert!(steps > 20, "only {steps} steps were tried");
    }

    #[test]
    fn two_power_cuts_in_a_row_do_no_harm_either() {
        let wants = ["new", "old"];
        for cut in (1..).step_by(3) {
            let d = Disk::new();
            if !d.switch_cut("new", cut) {
                break;
            }
            for again in (cut % 2..40).step_by(8) {
                for (second, last) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let d = Disk::new();
                    d.switch_cut("new", cut);
                    d.switch_cut(wants[second], again);
                    d.switch(wants[last]).unwrap();
                    d.is_all(wants[last]);
                }
            }
        }
    }

    #[test]
    fn a_version_that_is_not_there_changes_nothing() {
        let d = Disk::new();
        assert!(d.switch("other").is_err());
        assert!(d.switch("../old").is_err());
        assert!(!d.at(&format!("{STORE}/switching")).exists());
        assert!(!d.switch("old").unwrap());
        fs::remove_file(d.at(&format!("{STORE}/running"))).unwrap();
        assert!(d.switch("new").is_err());
    }

    #[test]
    fn links_in_the_home_are_not_followed() {
        let d = Disk::new();
        fs::remove_dir_all(d.at("home/tv/.config/labwc")).unwrap();
        symlink(d.at("etc"), d.at("home/tv/.config/labwc")).unwrap();
        d.switch("new").unwrap();
        assert!(!d.at("etc/rc.xml").exists());
    }

    #[test]
    fn accounts_are_merged_line_by_line() {
        let base = "root:x:0\ntv:x:1000\ngone:x:5\nmoved:x:6:/old\n";
        let now = "root:x:0\ntv:CHANGED:1000\nmoved:x:6:/old\nguest:x:1001\n";
        let new = "root:x:0\ntv:x:1000\ngone:x:5\nmoved:x:6:/new\nsystem:x:9\n";
        assert_eq!(
            merge_accounts(base, now, new),
            "root:x:0\ntv:CHANGED:1000\nmoved:x:6:/new\nguest:x:1001\nsystem:x:9\n"
        );
    }

    #[test]
    fn changes_in_etc_go_along() {
        let d = TempDir::new("etc");
        let (base, now, to) = (d.path().join("b"), d.path().join("c"), d.path().join("t"));
        for v in ["b", "c", "t"] {
            d.write(&format!("{v}/same"), "same");
            d.write(&format!("{v}/net/a"), "a");
            d.write(&format!("{v}/net/b"), "b");
            d.write(&format!("{v}/old/x"), "x");
        }
        d.write("c/net/a", "changed");
        fs::remove_file(now.join("net/b")).unwrap();
        fs::remove_dir_all(now.join("old")).unwrap();
        d.write("c/own/deep/file", "own");
        symlink("/usr/share/zoneinfo/Asia/Kolkata", now.join("localtime")).unwrap();
        d.write("t/net/new", "the version's");
        d.write("t/old/new", "the version's");
        d.write("c/pacman.d/mirrorlist", "another");
        assert_eq!(carry_over(&base, &now, &to).unwrap(), 5);
        let text = |p: &str| read(&to.join(p)).unwrap();
        assert_eq!(text("net/a").as_deref(), Some("changed"));
        assert_eq!(text("net/b"), None);
        assert_eq!(text("net/new").as_deref(), Some("the version's"));
        assert_eq!(text("own/deep/file").as_deref(), Some("own"));
        assert_eq!(text("old/x"), None);
        assert_eq!(text("old/new").as_deref(), Some("the version's"));
        assert_eq!(text("pacman.d/mirrorlist"), None);
        let zone = fs::read_link(to.join("localtime")).unwrap();
        assert_eq!(zone, Path::new("/usr/share/zoneinfo/Asia/Kolkata"));
        // Doing it twice changes nothing more.
        assert_eq!(carry_over(&base, &now, &to).unwrap(), 0);
    }

    /// Without being root, a test can't make the kernel's own marks: a named
    /// pipe stands for "deleted", a file `.all-new` for its note.
    struct Pretend;

    impl Overlay for Pretend {
        fn is_gone(&self, m: &Metadata) -> bool {
            m.file_type().is_fifo() || Kernel.is_gone(m)
        }
        fn is_all_new(&self, dir: &Path) -> bool {
            dir.join(".all-new").exists()
        }
        fn clean(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_version_is_the_running_one_with_the_changes() {
        let d = TempDir::new("build");
        d.write("usr/bin/same", "same");
        d.write("usr/bin/changed", "old");
        d.write("usr/bin/gone", "gone");
        d.write("usr/lib/dir/a", "a");
        d.write("usr/lib/fresh/old", "old");
        d.write("usr/lib/was-dir/a", "a");
        d.write("usr/lib/was-file", "file");
        symlink("same", d.path().join("usr/bin/link")).unwrap();
        d.write("up/bin/changed", "new");
        d.write("up/bin/added", "added");
        d.write("up/lib/fresh/.all-new", "");
        d.write("up/lib/fresh/new", "new");
        d.write("up/lib/was-dir", "file now");
        d.write("up/lib/was-file/a", "dir now");
        let pipe = std::process::Command::new("mkfifo")
            .arg(d.path().join("up/bin/gone"))
            .status();
        assert!(pipe.unwrap().success());
        fs::set_permissions(d.path().join("up/bin"), fs::Permissions::from_mode(0o711)).unwrap();

        let [usr, up, out] = ["usr", "up", "out"].map(|p| d.path().join(p));
        build(&usr, &up, &out, Unchanged::Linked, &Pretend).unwrap();
        let text = |p: &str| read(&out.join(p)).unwrap();
        assert_eq!(text("bin/same").as_deref(), Some("same"));
        assert_eq!(text("bin/changed").as_deref(), Some("new"));
        assert_eq!(text("bin/added").as_deref(), Some("added"));
        assert_eq!(text("bin/gone"), None);
        assert_eq!(text("lib/dir/a").as_deref(), Some("a"));
        assert_eq!(text("lib/fresh/old"), None);
        assert_eq!(text("lib/fresh/new").as_deref(), Some("new"));
        assert_eq!(text("lib/was-dir").as_deref(), Some("file now"));
        assert_eq!(text("lib/was-file/a").as_deref(), Some("dir now"));
        assert_eq!(
            fs::read_link(out.join("bin/link")).unwrap(),
            Path::new("same")
        );
        let number = |p: PathBuf| fs::metadata(p).unwrap().ino();
        assert_eq!(number(out.join("bin/same")), number(usr.join("bin/same")));
        assert_eq!(fs::metadata(out.join("bin")).unwrap().mode() & 0o777, 0o711);
        // The running one is as it was.
        assert_eq!(
            read(&usr.join("bin/changed")).unwrap().as_deref(),
            Some("old")
        );
        assert_eq!(
            read(&usr.join("bin/gone")).unwrap().as_deref(),
            Some("gone")
        );

        let copy = d.path().join("copy");
        fs::create_dir(d.path().join("none")).unwrap();
        build(
            &usr,
            &d.path().join("none"),
            &copy,
            Unchanged::Copied,
            &Pretend,
        )
        .unwrap();
        assert_ne!(number(copy.join("bin/same")), number(usr.join("bin/same")));
        assert_eq!(
            read(&copy.join("bin/same")).unwrap().as_deref(),
            Some("same")
        );
    }

    fn repo(path: &str) -> PathBuf {
        Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(path)
    }

    /// The other half, which puts a version together and looks after the
    /// boot menu, is a Python program.
    #[test]
    fn the_program_around_it_keeps_its_promises() {
        let out = std::process::Command::new("python3")
            .args(["-I", "-B"])
            .arg(repo("crates/catostv-core/tests/system-update.py"))
            .output()
            .expect("python3");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("OK"), "{said}");

        let program = repo("target-root/usr/local/lib/catostv/system-update");
        let program = fs::read_to_string(program).unwrap();
        let parts = PARTS.map(|(part, place)| format!("\"{part}\": \"{place}\""));
        let line = format!("\nPARTS = {{{}}}\n", parts.join(", "));
        assert!(program.contains(&line), "{line}");
    }

    /// An update replaces the files CatosTV brings for the TV's home, unless
    /// you changed them. What it ever brought is in a list.
    #[test]
    fn every_file_for_the_home_is_known() {
        let list = fs::read_to_string(repo("target-root/usr/share/catostv/home.sha256")).unwrap();
        let home = repo("target-root/home/catostv");
        let files = files_below(&home).unwrap();
        assert!(files.len() > 10);
        for file in files {
            let sum = std::process::Command::new("sha256sum")
                .stdin(fs::File::open(home.join(&file)).unwrap())
                .output()
                .expect("sha256sum");
            let sum = String::from_utf8(sum.stdout).unwrap();
            let sum = sum.split_whitespace().next().unwrap();
            let line = format!("{sum}  {}", file.display());
            assert!(
                list.lines().any(|l| l == line),
                "add this to target-root/usr/share/catostv/home.sha256 and keep the older ones:\n{line}"
            );
        }
    }

    #[test]
    fn the_start_up_image_gets_the_program() {
        let text = |p: &str| fs::read_to_string(repo("target-root").join(p)).unwrap();
        let on = text("etc/mkinitcpio.conf.d/50-catostv.conf");
        assert!(on.contains("\nHOOKS+=(catostv-versions)\n"));
        let hook = text("etc/initcpio/install/catostv-versions");
        let unit = "catostv-versions.service";
        assert!(hook.contains(&format!("add_systemd_unit {unit}")));
        let unit = text(&format!("etc/systemd/system/{unit}"));
        assert!(unit.contains("ExecStart=/usr/local/bin/catostv-versions switch /sysroot\n"));
        // Before anything reads the system's own files.
        assert!(unit.contains("\nBefore=initrd-root-fs.target\n"));
        assert!(unit.contains(&format!("={}\n", PARAMETER.trim_end_matches('='))));
        // A start that ends in the emergency shell counts as a failed try.
        let stranded = "etc/systemd/system/emergency.service.d/50-catostv.conf";
        assert!(hook.contains(&format!("add_file /{stranded}")));
        let command = "\nExecStartPre=-/usr/local/bin/catostv-versions stranded\n";
        assert!(text(stranded).contains(command));
        // A system from before there were versions gets all of it as well.
        let update = text("usr/local/lib/catostv/system-update");
        let gets = update.split("def put_hook").nth(1).unwrap();
        for file in [
            "etc/initcpio/install/catostv-versions",
            "etc/mkinitcpio.conf.d/50-catostv.conf",
            "etc/systemd/system/catostv-versions.service",
            stranded,
        ] {
            assert!(gets.contains(&format!("\"{file}\"")), "{file}");
        }
        // systemd mustn't call a new version good: it has to prove itself.
        let setup = text("usr/local/lib/catostv/post-install");
        assert!(setup.contains("systemctl mask systemd-bless-boot.service"));
        assert!(setup.contains("catostv-update-start.service"));
    }

    #[test]
    fn the_boot_entry_names_the_version() {
        let line = "root=UUID=1 rw quiet catostv.version=1.0.3.21-wii.2-ab12cd34 splash\n";
        assert_eq!(wanted(line), Some("1.0.3.21-wii.2-ab12cd34"));
        assert_eq!(wanted("root=UUID=1 rw"), None);
        assert_eq!(wanted("catostv.version=../etc"), None);
        assert_eq!(wanted("catostv.version="), None);
        assert!(!is_name(".hidden"));
    }
}
