use super::KeyEvent;

#[cfg(any(unix, windows))]
pub(super) mod tty_vt {
    use std::io::{self, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    use super::KeyEvent;

    pub(crate) enum ReadByte {
        Byte(u8),
        Eof,
        Resized,
    }

    pub(super) struct BufStdin {
        pub(super) buf: [u8; 4096],
        pub(super) pos: usize,
        pub(super) len: usize,
    }

    impl BufStdin {
        pub(super) const fn new() -> Self {
            Self {
                buf: [0u8; 4096],
                pos: 0,
                len: 0,
            }
        }

        pub(super) fn pop(&mut self) -> Option<u8> {
            if self.pos < self.len {
                let b = self.buf[self.pos];
                self.pos += 1;
                if self.pos == self.len {
                    self.pos = 0;
                    self.len = 0;
                }
                Some(b)
            } else {
                None
            }
        }
    }

    /// Alternate screen plus mouse reporting (clicks, drags, wheel). Without the latter,
    /// terminals turn the wheel into arrow keys here, and Up on an empty prompt opens the
    /// last note for editing.
    const ENTER_FULL_SCREEN: &[u8] = b"\x1b[?1049h\x1b[2J\x1b[H\x1b[?1002h\x1b[?1006h";
    pub(super) const LEAVE_FULL_SCREEN: &[u8] = b"\x1b[?1006l\x1b[?1002l\x1b[?1049l";

    /// True while the alternate screen is showing, so it is left exactly once.
    pub(super) static FULL_SCREEN_SHOWN: AtomicBool = AtomicBool::new(false);

    pub(super) fn enter_full_screen() {
        if !FULL_SCREEN_SHOWN.swap(true, Ordering::AcqRel) {
            let _ = io::stdout().write_all(ENTER_FULL_SCREEN);
        }
    }

    pub(super) fn leave_full_screen() {
        if FULL_SCREEN_SHOWN.swap(false, Ordering::AcqRel) {
            let _ = io::stdout().write_all(LEAVE_FULL_SCREEN);
            let _ = io::stdout().flush();
        }
    }

    /// Returns to the normal screen before a panic message prints, so it is not lost.
    pub(super) fn install_panic_hook() {
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        if INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            leave_full_screen();
            previous(info);
        }));
    }

    pub(super) static STDIN_BUF: Mutex<BufStdin> = Mutex::new(BufStdin::new());

    pub(crate) fn read_key_event<FB, FT>(
        mut read_blocking: FB,
        mut read_timeout: FT,
    ) -> io::Result<Option<KeyEvent>>
    where
        FB: FnMut() -> io::Result<ReadByte>,
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        loop {
            let first = match read_blocking()? {
                ReadByte::Byte(b) => b,
                ReadByte::Eof => return Ok(None),
                ReadByte::Resized => return Ok(Some(KeyEvent::Resize)),
            };

            let ev = match first {
                b'\r' => Some(KeyEvent::Enter),
                b'\n' => Some(KeyEvent::Newline),
                0x01 => Some(KeyEvent::CtrlA),
                0x02 => Some(KeyEvent::Left),
                0x03 => Some(KeyEvent::CtrlC),
                0x04 => Some(KeyEvent::CtrlD),
                0x05 => Some(KeyEvent::CtrlE),
                0x06 => Some(KeyEvent::Right),
                0x07 => Some(KeyEvent::CtrlG),
                0x08 | 0x7f => Some(KeyEvent::Backspace),
                0x09 => Some(KeyEvent::Tab),
                0x0b => Some(KeyEvent::CtrlK),
                0x0c => Some(KeyEvent::CtrlL),
                0x0e => Some(KeyEvent::CtrlN),
                0x10 => Some(KeyEvent::CtrlP),
                0x12 => Some(KeyEvent::CtrlR),
                0x13 => Some(KeyEvent::CtrlS),
                0x14 => Some(KeyEvent::CtrlT),
                0x15 => Some(KeyEvent::CtrlU),
                0x17 => Some(KeyEvent::CtrlW),
                0x18 => Some(KeyEvent::CtrlX),
                0x1a | 0x1f => Some(KeyEvent::CtrlZ),
                0x1b => decode_escape(&mut read_timeout)?,
                b if b < 0x20 => None,
                b => Some(KeyEvent::Char(decode_utf8_char(b, &mut read_timeout)?)),
            };

            if let Some(key) = ev {
                return Ok(Some(key));
            }
        }
    }

    fn decode_escape<FT>(read_timeout: &mut FT) -> io::Result<Option<KeyEvent>>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let Some(next) = read_timeout(25)? else {
            return Ok(Some(KeyEvent::Esc));
        };

        match next {
            b'\r' | b'\n' => Ok(Some(KeyEvent::Newline)),
            0x7f | 0x08 => Ok(Some(KeyEvent::CtrlW)),
            b'b' | b'B' => Ok(Some(KeyEvent::WordLeft)),
            b'f' | b'F' => Ok(Some(KeyEvent::WordRight)),
            b'd' | b'D' => Ok(Some(KeyEvent::DeleteWordRight)),
            b'O' => {
                let Some(ch) = read_timeout(25)? else {
                    return Ok(Some(KeyEvent::Esc));
                };
                Ok(match ch {
                    b'H' => Some(KeyEvent::Home),
                    b'F' => Some(KeyEvent::End),
                    b'A' => Some(KeyEvent::Up),
                    b'B' => Some(KeyEvent::Down),
                    b'C' => Some(KeyEvent::Right),
                    b'D' => Some(KeyEvent::Left),
                    _ => None,
                })
            }
            b'[' => decode_csi(read_timeout),
            _ => Ok(None),
        }
    }

    /// Decodes an SGR mouse report, `<button;column;row` ending in `M` (press or drag) or
    /// `m` (release). Other buttons and modified clicks are left alone.
    fn decode_mouse(report: &str) -> Option<KeyEvent> {
        let pressed = report.ends_with('M');
        let mut fields = report
            .strip_prefix('<')?
            .strip_suffix(['M', 'm'])?
            .splitn(3, ';')
            .map(|n| n.parse::<usize>().ok());
        let button = fields.next()??;
        let col = fields.next()??.checked_sub(1)?;
        let row = fields.next()??.checked_sub(1)?;
        match (button, pressed) {
            (0, true) => Some(KeyEvent::MouseDown(col, row)),
            (0, false) => Some(KeyEvent::MouseUp(col, row)),
            (32, true) => Some(KeyEvent::MouseDrag(col, row)),
            (64, true) => Some(KeyEvent::ScrollUp),
            (65, true) => Some(KeyEvent::ScrollDown),
            _ => None,
        }
    }

    fn decode_csi<FT>(read_timeout: &mut FT) -> io::Result<Option<KeyEvent>>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let mut seq = Vec::with_capacity(16);
        while seq.len() < 32 {
            let Some(b) = read_timeout(25)? else {
                break;
            };
            seq.push(b);
            if (0x40..=0x7e).contains(&b) {
                break;
            }
        }

        if seq == b"200~" {
            return read_bracketed_paste(read_timeout).map(Some);
        }

        let s = String::from_utf8_lossy(&seq);
        let ev = match s.as_ref() {
            "A" => KeyEvent::Up,
            "B" => KeyEvent::Down,
            "C" => KeyEvent::Right,
            "D" => KeyEvent::Left,
            "H" | "1~" => KeyEvent::Home,
            "F" | "4~" => KeyEvent::End,
            "3~" => KeyEvent::Delete,
            "5~" => KeyEvent::PageUp,
            "6~" => KeyEvent::PageDown,
            "Z" => KeyEvent::BackTab,
            mouse if mouse.starts_with('<') => return Ok(decode_mouse(mouse)),
            "1;2A" => KeyEvent::ShiftUp,
            "1;2B" => KeyEvent::ShiftDown,
            "1;3A" => KeyEvent::AltUp,
            "1;3B" => KeyEvent::AltDown,
            "1;3D" => KeyEvent::AltLeft,
            "1;3C" => KeyEvent::AltRight,
            "1;5D" | "1;9D" | "98;3u" | "98;9u" => KeyEvent::WordLeft,
            "1;5C" | "1;9C" | "102;3u" | "102;9u" => KeyEvent::WordRight,
            "3;3~" | "3;5~" | "100;3u" | "100;9u" => KeyEvent::DeleteWordRight,
            "127;3u" | "127;5u" | "8;3u" | "8;5u" => KeyEvent::CtrlW,
            "97;5u" => KeyEvent::CtrlA,
            "98;5u" => KeyEvent::Left,
            "99;5u" => KeyEvent::CtrlC,
            "100;5u" => KeyEvent::CtrlD,
            "101;5u" => KeyEvent::CtrlE,
            "102;5u" => KeyEvent::Right,
            "103;5u" => KeyEvent::CtrlG,
            "107;5u" => KeyEvent::CtrlK,
            "108;5u" => KeyEvent::CtrlL,
            "110;5u" => KeyEvent::CtrlN,
            "112;5u" => KeyEvent::CtrlP,
            "114;5u" => KeyEvent::CtrlR,
            "115;5u" => KeyEvent::CtrlS,
            "116;5u" => KeyEvent::CtrlT,
            "117;5u" => KeyEvent::CtrlU,
            "119;5u" => KeyEvent::CtrlW,
            "120;5u" => KeyEvent::CtrlX,
            "122;5u" | "95;5u" | "47;5u" | "45;7u" => KeyEvent::CtrlZ,
            "13u" => KeyEvent::Enter,
            "27u" => KeyEvent::Esc,
            "9u" => KeyEvent::Tab,
            "9;2u" => KeyEvent::BackTab,
            "127u" => KeyEvent::Backspace,
            "27;2;32~" | "32;2u" => KeyEvent::Char(' '),
            "13;2u" | "13;3u" | "13;5u" | "27;2;13~" | "27;3;13~" | "27;5;13~" => KeyEvent::Newline,
            _ => return Ok(None),
        };
        Ok(Some(ev))
    }

    fn read_bracketed_paste<FT>(read_timeout: &mut FT) -> io::Result<KeyEvent>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        const MAX_PASTE_BYTES: usize = 1024 * 1024;
        let mut bytes = Vec::new();
        let end_marker = b"\x1b[201~";
        let mut tail = [0u8; 6];
        let mut tail_len = 0usize;
        let mut overflow = 0usize;
        let mut idle_retries = 0u8;
        loop {
            match read_timeout(250)? {
                Some(b) => {
                    idle_retries = 0;
                    if bytes.len() < MAX_PASTE_BYTES {
                        bytes.push(b);
                    } else {
                        overflow += 1;
                    }
                    if tail_len < end_marker.len() {
                        tail[tail_len] = b;
                        tail_len += 1;
                    } else {
                        tail.copy_within(1.., 0);
                        tail[end_marker.len() - 1] = b;
                    }
                    if tail_len == end_marker.len() && &tail == end_marker {
                        let trim_marker = end_marker.len().saturating_sub(overflow);
                        bytes.truncate(bytes.len().saturating_sub(trim_marker));
                        break;
                    }
                }
                None => {
                    idle_retries += 1;
                    if idle_retries >= 8 {
                        break;
                    }
                }
            }
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(KeyEvent::Paste(text))
    }

    fn decode_utf8_char<FT>(first: u8, read_timeout: &mut FT) -> io::Result<char>
    where
        FT: FnMut(i32) -> io::Result<Option<u8>>,
    {
        let expected_len = if first & 0b1000_0000 == 0 {
            1
        } else if first & 0b1110_0000 == 0b1100_0000 {
            2
        } else if first & 0b1111_0000 == 0b1110_0000 {
            3
        } else if first & 0b1111_1000 == 0b1111_0000 {
            4
        } else {
            return Ok(char::REPLACEMENT_CHARACTER);
        };

        let mut buf = [first, 0, 0, 0];
        for slot in &mut buf[1..expected_len] {
            let Some(b) = read_timeout(25)? else {
                return Ok(char::REPLACEMENT_CHARACTER);
            };
            *slot = b;
        }
        Ok(std::str::from_utf8(&buf[..expected_len])
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or(char::REPLACEMENT_CHARACTER))
    }
}

#[cfg(unix)]
pub mod unix_tty {
    use std::cell::UnsafeCell;
    use std::io::{self, Write};
    use std::mem::MaybeUninit;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::tty_vt::{self, ReadByte, STDIN_BUF};
    use super::KeyEvent;

    struct SavedTermios(UnsafeCell<MaybeUninit<libc::termios>>);

    // SAFETY: Writes occur only in `RawTerminal::enter` while `ORIG_TERMIOS_READY` and
    // `RAW_ACTIVE` are false; signal handler reads only when both are true.
    unsafe impl Sync for SavedTermios {}

    static RESIZED: AtomicBool = AtomicBool::new(false);
    static SIGWINCH_INSTALLED: AtomicBool = AtomicBool::new(false);
    static TERM_SIGNALS_INSTALLED: AtomicBool = AtomicBool::new(false);
    static RAW_ACTIVE: AtomicBool = AtomicBool::new(false);
    static ORIG_TERMIOS_READY: AtomicBool = AtomicBool::new(false);
    static ORIG_TERMIOS: SavedTermios = SavedTermios(UnsafeCell::new(MaybeUninit::uninit()));

    extern "C" fn handle_sigwinch(_sig: libc::c_int) {
        RESIZED.store(true, Ordering::Release);
    }

    extern "C" fn handle_termination_signal(sig: libc::c_int) {
        if RAW_ACTIVE.swap(false, Ordering::AcqRel) {
            let seq = b"\x1b[<u\x1b[>4;0m\x1b[?2004l\x1b[?25h";
            // SAFETY: `libc::write` is async-signal-safe and `seq` is a static byte slice.
            unsafe {
                let _ = libc::write(libc::STDOUT_FILENO, seq.as_ptr().cast(), seq.len());
            }
            if tty_vt::FULL_SCREEN_SHOWN.swap(false, Ordering::AcqRel) {
                let seq = tty_vt::LEAVE_FULL_SCREEN;
                // SAFETY: as above; `seq` is a static byte slice.
                unsafe {
                    let _ = libc::write(libc::STDOUT_FILENO, seq.as_ptr().cast(), seq.len());
                }
            }
            if ORIG_TERMIOS_READY.load(Ordering::Acquire) {
                // SAFETY: `ORIG_TERMIOS` was initialized before `ORIG_TERMIOS_READY` became true
                // and is not mutated while `RAW_ACTIVE` is true; `tcsetattr` is async-signal-safe.
                unsafe {
                    let orig_ptr = (*ORIG_TERMIOS.0.get()).as_ptr();
                    libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, orig_ptr);
                }
            }
        }
        // SAFETY: Resetting the signal disposition to `SIG_DFL` and re-raising via
        // `sigaction` + `raise` are async-signal-safe.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut());
            libc::raise(sig);
        }
    }

    fn install_sigwinch_handler() {
        if SIGWINCH_INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: `sa` is zero-initialized and populated with a valid C signal handler for `SIGWINCH`.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handle_sigwinch as *const () as usize;
            sa.sa_flags = 0;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGWINCH, &sa, std::ptr::null_mut());
        }
    }

    fn install_termination_handlers() {
        if TERM_SIGNALS_INSTALLED.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: `sa` is zero-initialized, masks the three termination signals during execution,
        // and registers an async-signal-safe handler on `SIGTERM`, `SIGHUP`, and `SIGQUIT`.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handle_termination_signal as *const () as usize;
            sa.sa_flags = 0;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaddset(&mut sa.sa_mask, libc::SIGTERM);
            libc::sigaddset(&mut sa.sa_mask, libc::SIGHUP);
            libc::sigaddset(&mut sa.sa_mask, libc::SIGQUIT);
            libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGHUP, &sa, std::ptr::null_mut());
            libc::sigaction(libc::SIGQUIT, &sa, std::ptr::null_mut());
        }
    }

    pub struct RawTerminal {
        orig: libc::termios,
        active: bool,
        full_screen: bool,
    }

    impl RawTerminal {
        pub fn enter(full_screen: bool) -> io::Result<Self> {
            let mut orig = MaybeUninit::<libc::termios>::uninit();
            // SAFETY: `orig.as_mut_ptr()` points to valid uninitialized `termios` storage.
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, orig.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `tcgetattr` succeeded and initialized `orig`.
            let orig = unsafe { orig.assume_init() };
            ORIG_TERMIOS_READY.store(false, Ordering::Release);
            // SAFETY: `ORIG_TERMIOS_READY` and `RAW_ACTIVE` are false, so no signal handler reads `ORIG_TERMIOS`.
            unsafe {
                *ORIG_TERMIOS.0.get() = MaybeUninit::new(orig);
            }
            ORIG_TERMIOS_READY.store(true, Ordering::Release);
            let mut term = Self {
                orig,
                active: false,
                full_screen,
            };
            term.apply_raw()?;
            Ok(term)
        }

        pub fn suspend(&mut self) {
            {
                let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
                guard.pos = 0;
                guard.len = 0;
            }
            if !self.active {
                return;
            }
            RAW_ACTIVE.store(false, Ordering::Release);
            let _ = io::stdout().write_all(b"\x1b[<u\x1b[>4;0m\x1b[?2004l\x1b[?25h");
            tty_vt::leave_full_screen();
            let _ = io::stdout().flush();
            // SAFETY: `self.orig` is a valid `termios` obtained from `tcgetattr`.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.orig);
            }
            self.active = false;
        }

        pub fn resume(&mut self) -> io::Result<()> {
            if self.active {
                return Ok(());
            }
            self.apply_raw()
        }

        fn apply_raw(&mut self) -> io::Result<()> {
            install_sigwinch_handler();
            install_termination_handlers();
            let mut raw = self.orig;
            raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::INLCR);
            raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;

            // SAFETY: `raw` is a valid `termios` struct derived from `self.orig`.
            if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) } != 0 {
                return Err(io::Error::last_os_error());
            }
            RAW_ACTIVE.store(true, Ordering::Release);
            if self.full_screen {
                tty_vt::install_panic_hook();
                tty_vt::enter_full_screen();
            }
            let _ = io::stdout().write_all(b"\x1b[?2004h\x1b[>4;1m\x1b[>1u");
            let _ = io::stdout().flush();
            self.active = true;
            Ok(())
        }
    }

    impl Drop for RawTerminal {
        fn drop(&mut self) {
            self.suspend();
        }
    }

    pub fn term_width() -> usize {
        term_size().0
    }

    pub fn term_size() -> (usize, usize) {
        let mut ws = MaybeUninit::<libc::winsize>::zeroed();
        // SAFETY: `ws.as_mut_ptr()` points to valid zero-initialized `winsize` storage for `TIOCGWINSZ`.
        let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, ws.as_mut_ptr()) };
        if rc == 0 {
            // SAFETY: `ioctl(TIOCGWINSZ)` succeeded and populated `ws`.
            let ws = unsafe { ws.assume_init() };
            if ws.ws_col > 0 && ws.ws_row > 0 {
                return (ws.ws_col as usize, ws.ws_row as usize);
            }
        }
        (80, 24)
    }

    pub fn read_key_event() -> io::Result<Option<KeyEvent>> {
        tty_vt::read_key_event(read_byte_blocking, read_byte_timeout)
    }

    fn read_byte_blocking() -> io::Result<ReadByte> {
        if RESIZED.swap(false, Ordering::AcqRel) {
            return Ok(ReadByte::Resized);
        }
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(ReadByte::Byte(b));
        }
        loop {
            // SAFETY: `guard.buf` is a valid mutable byte buffer of length `guard.buf.len()`.
            let n = unsafe {
                libc::read(
                    libc::STDIN_FILENO,
                    guard.buf.as_mut_ptr().cast(),
                    guard.buf.len(),
                )
            };
            if n > 0 {
                guard.len = n as usize;
                guard.pos = 1;
                let b = guard.buf[0];
                if guard.pos == guard.len {
                    guard.pos = 0;
                    guard.len = 0;
                }
                return Ok(ReadByte::Byte(b));
            }
            if n == 0 {
                return Ok(ReadByte::Eof);
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                if RESIZED.swap(false, Ordering::AcqRel) {
                    return Ok(ReadByte::Resized);
                }
                continue;
            }
            return Err(err);
        }
    }

    pub fn has_pending_input() -> bool {
        {
            let guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
            if guard.pos < guard.len {
                return true;
            }
        }
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` points to a valid `pollfd` struct of length 1.
        let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
        rc > 0 && (pfd.revents & libc::POLLIN) != 0
    }

    fn read_byte_timeout(timeout_ms: i32) -> io::Result<Option<u8>> {
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(Some(b));
        }
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: `pfd` points to a valid `pollfd` struct of length 1.
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if rc == 0 {
                return Ok(None);
            }
            // SAFETY: `guard.buf` is a valid mutable byte buffer of length `guard.buf.len()`.
            let n = unsafe {
                libc::read(
                    libc::STDIN_FILENO,
                    guard.buf.as_mut_ptr().cast(),
                    guard.buf.len(),
                )
            };
            if n > 0 {
                guard.len = n as usize;
                guard.pos = 1;
                let b = guard.buf[0];
                if guard.pos == guard.len {
                    guard.pos = 0;
                    guard.len = 0;
                }
                return Ok(Some(b));
            }
            if n == 0 {
                return Ok(None);
            }
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
    }
}

#[cfg(windows)]
pub mod win_tty {
    use std::ffi::c_void;
    use std::io::{self, Write};
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::tty_vt::{self, ReadByte, STDIN_BUF};
    use super::KeyEvent;

    static WIN_RESIZED: AtomicBool = AtomicBool::new(false);

    type Handle = *mut c_void;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;

    const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    const ENABLE_LINE_INPUT: u32 = 0x0002;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const KEY_EVENT: u16 = 0x0001;
    const WINDOW_BUFFER_SIZE_EVENT: u16 = 0x0004;

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ConsoleScreenBufferInfo {
        dw_size: Coord,
        dw_cursor_position: Coord,
        w_attributes: u16,
        sr_window: SmallRect,
        dw_maximum_window_size: Coord,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct KeyEventRecord {
        b_key_down: i32,
        w_repeat_count: u16,
        w_virtual_key_code: u16,
        w_virtual_scan_code: u16,
        unicode_char: u16,
        dw_control_key_state: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputEvent {
        key: KeyEventRecord,
        raw: [u32; 4],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct InputRecord {
        event_type: u16,
        event: InputEvent,
    }

    impl Default for InputRecord {
        fn default() -> Self {
            Self {
                event_type: 0,
                event: InputEvent { raw: [0; 4] },
            }
        }
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> Handle;
        fn GetConsoleMode(h_console_handle: Handle, lp_mode: *mut u32) -> i32;
        fn SetConsoleMode(h_console_handle: Handle, dw_mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(
            h_console_output: Handle,
            lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn PeekConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: u32,
            lp_number_of_events_read: *mut u32,
        ) -> i32;
        fn ReadConsoleInputW(
            h_console_input: Handle,
            lp_buffer: *mut InputRecord,
            n_length: u32,
            lp_number_of_events_read: *mut u32,
        ) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
    }

    pub struct RawTerminal {
        in_handle: Handle,
        out_handle: Handle,
        orig_in_mode: u32,
        orig_out_mode: u32,
        active: bool,
        full_screen: bool,
    }

    // SAFETY: Windows console `HANDLE`s are thread-safe OS handles when owned exclusively by `RawTerminal`.
    unsafe impl Send for RawTerminal {}

    impl RawTerminal {
        pub fn enter(full_screen: bool) -> io::Result<Self> {
            // SAFETY: `GetStdHandle` is an FFI query returning the process standard handles.
            let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
            // SAFETY: `GetStdHandle` is an FFI query returning the process standard handles.
            let out_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
            if in_handle.is_null()
                || in_handle == INVALID_HANDLE_VALUE
                || out_handle.is_null()
                || out_handle == INVALID_HANDLE_VALUE
            {
                return Err(io::Error::last_os_error());
            }
            let mut orig_in_mode = 0u32;
            // SAFETY: `in_handle` is a validated console handle and `orig_in_mode` is a valid out-pointer.
            if unsafe { GetConsoleMode(in_handle, &mut orig_in_mode) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut orig_out_mode = 0u32;
            // SAFETY: `out_handle` is a validated console handle and `orig_out_mode` is a valid out-pointer.
            if unsafe { GetConsoleMode(out_handle, &mut orig_out_mode) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut term = Self {
                in_handle,
                out_handle,
                orig_in_mode,
                orig_out_mode,
                active: false,
                full_screen,
            };
            term.apply_raw()?;
            Ok(term)
        }

        pub fn suspend(&mut self) {
            {
                let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
                guard.pos = 0;
                guard.len = 0;
            }
            if !self.active {
                return;
            }
            let _ = io::stdout().write_all(b"\x1b[<u\x1b[>4;0m\x1b[?2004l\x1b[?25h");
            tty_vt::leave_full_screen();
            let _ = io::stdout().flush();
            // SAFETY: Restoring saved console modes on validated handles.
            unsafe {
                SetConsoleMode(self.in_handle, self.orig_in_mode);
                SetConsoleMode(self.out_handle, self.orig_out_mode);
            }
            self.active = false;
        }

        pub fn resume(&mut self) -> io::Result<()> {
            if self.active {
                return Ok(());
            }
            self.apply_raw()
        }

        fn apply_raw(&mut self) -> io::Result<()> {
            let raw_in = (self.orig_in_mode
                & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT))
                | ENABLE_VIRTUAL_TERMINAL_INPUT;
            // SAFETY: `self.in_handle` is a validated console input handle.
            if unsafe { SetConsoleMode(self.in_handle, raw_in) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let raw_out = self.orig_out_mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            // SAFETY: `self.out_handle` is a validated console output handle.
            if unsafe { SetConsoleMode(self.out_handle, raw_out) } == 0 {
                let err = io::Error::last_os_error();
                // SAFETY: Roll back input console mode on output mode setup failure.
                unsafe {
                    SetConsoleMode(self.in_handle, self.orig_in_mode);
                }
                return Err(err);
            }
            if self.full_screen {
                tty_vt::install_panic_hook();
                tty_vt::enter_full_screen();
            }
            let _ = io::stdout().write_all(b"\x1b[?2004h\x1b[>4;1m\x1b[>1u");
            let _ = io::stdout().flush();
            self.active = true;
            Ok(())
        }
    }

    impl Drop for RawTerminal {
        fn drop(&mut self) {
            self.suspend();
        }
    }

    pub fn term_width() -> usize {
        term_size().0
    }

    pub fn term_size() -> (usize, usize) {
        // SAFETY: `GetStdHandle` is an FFI query returning the standard output handle.
        let out_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if !out_handle.is_null() && out_handle != INVALID_HANDLE_VALUE {
            let mut info = ConsoleScreenBufferInfo::default();
            // SAFETY: `out_handle` is validated and `info` is a valid out-pointer.
            if unsafe { GetConsoleScreenBufferInfo(out_handle, &mut info) } != 0 {
                let cols = (info.sr_window.right - info.sr_window.left + 1).max(0) as usize;
                let rows = (info.sr_window.bottom - info.sr_window.top + 1).max(0) as usize;
                if cols > 0 && rows > 0 {
                    return (cols, rows);
                }
            }
        }
        (80, 24)
    }

    pub fn read_key_event() -> io::Result<Option<KeyEvent>> {
        tty_vt::read_key_event(read_byte_blocking, read_byte_timeout)
    }

    enum ConsoleReady {
        VtBytesReady,
        Resized,
        TimedOut,
    }

    fn is_modifier_vk(vk: u16) -> bool {
        matches!(
            vk,
            0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5
        )
    }

    fn drain_non_vt_console_events(in_handle: Handle, allow_resize: bool) -> ConsoleReady {
        let mut rec = InputRecord::default();
        let mut read = 0u32;
        loop {
            // SAFETY: `in_handle` is a validated handle and `rec` / `read` are valid out-pointers.
            let peek_ok = unsafe { PeekConsoleInputW(in_handle, &mut rec, 1, &mut read) };
            if peek_ok == 0 {
                // Non-console input handle (e.g. pipe/mintty): defer directly to WaitForSingleObject/ReadFile.
                return ConsoleReady::VtBytesReady;
            }
            if read == 0 {
                return ConsoleReady::TimedOut;
            }
            if rec.event_type == KEY_EVENT {
                // SAFETY: `rec.event_type == KEY_EVENT` selects the `key` union variant.
                let key = unsafe { rec.event.key };
                if key.b_key_down != 0
                    && (key.unicode_char != 0 || !is_modifier_vk(key.w_virtual_key_code))
                {
                    return ConsoleReady::VtBytesReady;
                }
            }
            let mut consumed = InputRecord::default();
            let mut consumed_n = 0u32;
            // SAFETY: `in_handle` is a validated handle and `consumed` / `consumed_n` are valid out-pointers.
            let _ = unsafe { ReadConsoleInputW(in_handle, &mut consumed, 1, &mut consumed_n) };
            if rec.event_type == WINDOW_BUFFER_SIZE_EVENT {
                if allow_resize {
                    return ConsoleReady::Resized;
                }
                WIN_RESIZED.store(true, Ordering::Release);
            }
        }
    }

    fn wait_for_vt_ready(
        in_handle: Handle,
        timeout: Option<std::time::Duration>,
        allow_resize: bool,
    ) -> io::Result<ConsoleReady> {
        let deadline = timeout.map(|d| std::time::Instant::now() + d);
        loop {
            match drain_non_vt_console_events(in_handle, allow_resize) {
                ConsoleReady::VtBytesReady => return Ok(ConsoleReady::VtBytesReady),
                ConsoleReady::Resized => return Ok(ConsoleReady::Resized),
                ConsoleReady::TimedOut => {}
            }
            let wait_ms = match deadline {
                None => INFINITE,
                Some(dl) => {
                    let rem = dl.saturating_duration_since(std::time::Instant::now());
                    if rem.is_zero() {
                        return Ok(ConsoleReady::TimedOut);
                    }
                    rem.as_millis().min(u32::MAX as u128) as u32
                }
            };
            // SAFETY: `in_handle` is a validated waitable console input handle.
            let wait = unsafe { WaitForSingleObject(in_handle, wait_ms) };
            if wait == WAIT_TIMEOUT {
                return Ok(ConsoleReady::TimedOut);
            }
            if wait != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
        }
    }

    pub fn has_pending_input() -> bool {
        {
            let guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
            if guard.pos < guard.len {
                return true;
            }
        }
        // SAFETY: `GetStdHandle` is an FFI query returning the standard input handle.
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return false;
        }
        matches!(
            drain_non_vt_console_events(in_handle, false),
            ConsoleReady::VtBytesReady
        ) && {
            // SAFETY: `in_handle` is a validated waitable handle with 0ms poll timeout.
            unsafe { WaitForSingleObject(in_handle, 0) == WAIT_OBJECT_0 }
        }
    }

    fn read_byte_blocking() -> io::Result<ReadByte> {
        if WIN_RESIZED.swap(false, Ordering::AcqRel) {
            return Ok(ReadByte::Resized);
        }
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(ReadByte::Byte(b));
        }
        // SAFETY: `GetStdHandle` is an FFI query returning the standard input handle.
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        if matches!(
            wait_for_vt_ready(in_handle, None, true)?,
            ConsoleReady::Resized
        ) {
            WIN_RESIZED.store(false, Ordering::Release);
            return Ok(ReadByte::Resized);
        }
        let mut read_bytes = 0u32;
        // SAFETY: `in_handle` is validated and `guard.buf` is a valid mutable byte buffer.
        let ok = unsafe {
            ReadFile(
                in_handle,
                guard.buf.as_mut_ptr(),
                guard.buf.len() as u32,
                &mut read_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_bytes == 0 {
            return Ok(ReadByte::Eof);
        }
        guard.len = read_bytes as usize;
        guard.pos = 1;
        let b = guard.buf[0];
        if guard.pos == guard.len {
            guard.pos = 0;
            guard.len = 0;
        }
        Ok(ReadByte::Byte(b))
    }

    fn read_byte_timeout(timeout_ms: i32) -> io::Result<Option<u8>> {
        let mut guard = STDIN_BUF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = guard.pop() {
            return Ok(Some(b));
        }
        // SAFETY: `GetStdHandle` is an FFI query returning the standard input handle.
        let in_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        if in_handle.is_null() || in_handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let timeout = std::time::Duration::from_millis(timeout_ms.max(0) as u64);
        match wait_for_vt_ready(in_handle, Some(timeout), false)? {
            ConsoleReady::TimedOut | ConsoleReady::Resized => return Ok(None),
            ConsoleReady::VtBytesReady => {}
        }
        let mut read_bytes = 0u32;
        // SAFETY: `in_handle` is validated and `guard.buf` is a valid mutable byte buffer.
        let ok = unsafe {
            ReadFile(
                in_handle,
                guard.buf.as_mut_ptr(),
                guard.buf.len() as u32,
                &mut read_bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if read_bytes == 0 {
            return Ok(None);
        }
        guard.len = read_bytes as usize;
        guard.pos = 1;
        let b = guard.buf[0];
        if guard.pos == guard.len {
            guard.pos = 0;
            guard.len = 0;
        }
        Ok(Some(b))
    }
}
