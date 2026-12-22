use std::{
    fmt,
    io::{self, Write},
};

fn write_line(writer: &mut impl Write, args: fmt::Arguments<'_>) {
    // Logging is best-effort: a broken pipe or detached console is not an
    // application failure, particularly while holding an operation guard.
    let _ = writeln!(writer, "{args}");
}

pub(crate) fn stderr(args: fmt::Arguments<'_>) {
    write_line(&mut io::stderr().lock(), args);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct ClosedPipe;

    impl Write for ClosedPipe {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(232))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from_raw_os_error(232))
        }
    }

    #[test]
    fn closed_stderr_does_not_poison_operation_lock() {
        let operation = Mutex::new(());
        {
            let _guard = operation.lock().unwrap();
            write_line(&mut ClosedPipe, format_args!("worker {}", 0));
        }
        assert!(operation.lock().is_ok());
    }

    #[test]
    fn normal_console_log_preserves_formatted_line() {
        let mut output = Vec::new();
        write_line(&mut output, format_args!("[audit] {}", 42));
        assert_eq!(output, b"[audit] 42\n");
    }
}
