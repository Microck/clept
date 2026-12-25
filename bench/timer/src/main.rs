//! Times a clipboard history from outside, the same way for every tool. bench/README.md says what is
//! measured and why. Each command prints one line of JSON per trial.
//!
//!   clept-bench display [<width>x<height>]          sets the size of the main display, says what it is
//!   clept-bench selftest <runs>                     times a list of its own, which it also draws late on purpose
//!   clept-bench floor                               shows a ready list on Ctrl+Shift+F11, until it is stopped
//!   clept-bench fill <count> <gap-ms>               copies the made-up clips, one by one
//!   clept-bench open <keys> <runs> <picture>        from the shortcut to the list
//!   clept-bench search <keys> <focus> <runs> <count> <picture>   from the last key of a search to its results
//!   clept-bench recall <keys> <focus> <pick> <count>             finds ten of the clips and copies them back
//!
//! Keys are joined with "+" and pressed together, as in ctrl+shift+d. `focus` is what puts the cursor
//! into the search field and `pick` is what takes the first result: keys joined with ",", pressed one
//! after another, or "-" for none. `picture` is a file for the last screen, as proof.

// Only the Windows half uses it so far.
#[cfg_attr(not(windows), allow(dead_code))]
mod judge;
#[cfg(windows)]
mod windows_timer;

#[cfg(windows)]
fn main() {
    windows_timer::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("There is only a timer for Windows so far.");
    std::process::exit(1);
}
