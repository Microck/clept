
/// DIAGNOSTIC, and not in any program: the encoder alone, on a clip that is already in memory. build.sh puts this under
/// src/win/formats.rs after the programs are built.
#[cfg(test)]
mod stage {
    use super::*;
    use std::hint::black_box;
    use std::io::Write;
    use std::time::Instant;

    /// PROCESS_MEMORY_COUNTERS_EX: the seventh size is the commit now, the eighth the highest of the process.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        sizes: [usize; 9],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut Counters, size: u32) -> i32;
    }

    fn commit() -> (usize, usize) {
        let size = size_of::<Counters>() as u32;
        let mut counters = Counters { size, ..Default::default() };
        // -1 is this process.
        assert_ne!(unsafe { K32GetProcessMemoryInfo(-1isize as HANDLE, &mut counters, size) }, 0);
        (counters.sizes[6], counters.sizes[7])
    }

    fn letter(at: usize) -> u8 {
        b'a' + (at % 26) as u8
    }

    fn clip(letters: usize) -> Clip {
        let text: Vec<u8> = (0..letters).map(letter).collect();
        Clip { kind: Kind::Text, size: (0, 0), text: String::new(), formats: vec![(TEXT.to_owned(), text)] }
    }

    /// Each unit against its formula, without a buffer.
    fn right(formats: &mut Vec<(u32, Block)>, letters: usize) -> bool {
        let [(format, block)] = &mut formats[..] else { return false };
        *format == CF_UNICODETEXT as u32
            && block.len == letters * 2 + 2
            && block.with(|bytes| bytes.as_chunks::<2>().0.iter().enumerate().all(|(at, unit)| *unit == [if at < letters { letter(at) } else { 0 }, 0])).unwrap()
    }

    #[test]
    #[ignore = "a diagnostic, for a machine that is thrown away"]
    fn native_stage() {
        let var = |name: &str| std::env::var(name).unwrap();
        let mut all_right = true;
        let mut small = [0; 2];
        for (ns, (letters, calls)) in small.iter_mut().zip([(10, 10_000), (4_096, 1_000)]) {
            let clip = clip(letters);
            let start = Instant::now();
            for _ in 0..calls {
                black_box(for_windows(black_box(&clip), false).unwrap());
            }
            *ns = start.elapsed().as_nanos() / calls;
            all_right &= right(&mut for_windows(&clip, false).unwrap(), letters);
        }
        // Last, as Windows keeps the highest commit for the life of the process.
        let clip = clip(25_000_000);
        let (before, peak_before) = commit();
        let start = Instant::now();
        let mut formats = for_windows(black_box(&clip), false).unwrap();
        let big = start.elapsed().as_nanos();
        let peak = commit().1;
        all_right &= right(&mut formats, 25_000_000);
        let mut file = std::fs::OpenOptions::new().append(true).create(true).open(var("ROWS")).unwrap();
        writeln!(
            file,
            r#"{{"step":"stage","arm":"{}","block":{},"ns_10":{},"ns_4096":{},"ns_big":{big},"before":{before},"peak_before":{peak_before},"peak":{peak},"right":{all_right}}}"#,
            var("ARM"), var("BLOCK"), small[0], small[1]
        ).unwrap();
    }
}
