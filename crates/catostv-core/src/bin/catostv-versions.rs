//! `catostv-versions`, two versions of the system on one disk
//! (docs/UPDATES.md). The work is in `catostv_core::versions`.
//!
//! ```text
//! catostv-versions switch ROOT          put the version in place that the kernel's
//!                                       command line names (in the start-up image)
//! catostv-versions switch ROOT NAME     put that one in place
//! catostv-versions build BASE UPPER OUT --linked|--copied
//!                                       OUT = BASE with an overlay's changes
//! catostv-versions stranded             start the computer again, if this start
//!                                       is a new version's try
//! ```
//!
//! Runs as root, from mkinitcpio's hook `catostv-versions`, from
//! `/usr/local/lib/catostv/system-update` and from the emergency shell
//! (`emergency.service.d/50-catostv.conf`).

use catostv_core::versions::{self, Kernel, Unchanged};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: catostv-versions switch ROOT [NAME]
       catostv-versions build BASE UPPER OUT --linked|--copied
       catostv-versions stranded";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["switch", root] => {
            let line = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
            match versions::wanted(&line) {
                Some(name) => {
                    let result = switch(root, name);
                    if let Err(e) = &result {
                        restart_unless_it_fits(root, e);
                    }
                    result
                }
                None => Ok("no version asked for".into()),
            }
        }
        ["switch", root, name] => switch(root, name),
        ["build", base, upper, out, how @ ("--linked" | "--copied")] => {
            let how = if how == "--linked" {
                Unchanged::Linked
            } else {
                Unchanged::Copied
            };
            let [base, upper, out] = [base, upper, out].map(Path::new);
            versions::build(base, upper, out, how, &Kernel)
                .map(|()| format!("{} is complete", out.display()))
                .map_err(|e| format!("{}: {e}", out.display()))
        }
        ["stranded"] => {
            if !versions::on_trial(Path::new("/sys/firmware/efi/efivars")) {
                return ExitCode::SUCCESS;
            }
            restart("the new version can't start");
            Err("the computer doesn't start again".into())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(what) => {
            println!("catostv-versions: {what}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("catostv-versions: {e}");
            ExitCode::FAILURE
        }
    }
}

/// At start-up, when the swap failed. What is in place may belong to another
/// kernel than the one that runs, and can't start properly then. So start the
/// computer again: the swap goes on where it stopped, or the boot menu has
/// counted enough tries and takes the other version.
fn restart_unless_it_fits(root: &str, why: &str) {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    if !versions::fits_kernel(Path::new(root), &release) {
        restart(why);
    }
}

fn restart(why: &str) {
    unsafe extern "C" {
        fn sync();
        fn reboot(how: i32) -> i32;
    }
    const RESTART: i32 = 0x0123_4567; // RB_AUTOBOOT in <sys/reboot.h>
    eprintln!("catostv-versions: {why}");
    eprintln!("catostv-versions: starting the computer again in 10 seconds");
    std::thread::sleep(std::time::Duration::from_secs(10));
    // SAFETY: two system calls without pointers.
    unsafe {
        sync();
        reboot(RESTART);
    }
}

fn switch(root: &str, name: &str) -> Result<String, String> {
    match versions::switch(Path::new(root), name) {
        Ok(true) => Ok(format!("version {name} is in place now")),
        Ok(false) => Ok(format!("version {name} was in place")),
        Err(e) => Err(e.to_string()),
    }
}
