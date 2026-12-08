use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

pub(super) fn xml(command: &Command, directory: &Path) -> io::Result<String> {
    let host = host()?;
    let image = escape(text(host.as_os_str())?);
    let directory = escape(text(directory.as_os_str())?);
    let arguments = escape(&arguments(command)?);
    Ok(format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType>
<RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
<ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Hidden>true</Hidden></Settings>
<Actions Context="Author"><Exec><Command>{image}</Command><Arguments>{arguments}</Arguments>
<WorkingDirectory>{directory}</WorkingDirectory></Exec></Actions></Task>"#
    ))
}

fn host() -> io::Result<PathBuf> {
    let size = unsafe { GetSystemDirectoryW(null_mut(), 0) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u16; size as usize];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), size) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= size {
        return Err(io::Error::other(
            "System directory path exceeded buffer size",
        ));
    }
    let mut path = PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
    path.push("conhost.exe");
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "conhost.exe was not found in System32",
        ));
    }
    Ok(path)
}

fn arguments(command: &Command) -> io::Result<String> {
    let mut parts = vec![
        String::from("--headless"),
        quote(text(command.get_program())?),
    ];
    for value in command.get_args() {
        parts.push(quote(text(value)?));
    }
    Ok(parts.join(" "))
}

fn text(value: &OsStr) -> io::Result<&str> {
    let value = value
        .to_str()
        .ok_or_else(|| io::Error::other("Task Scheduler paths must be UTF-8"))?;
    if value.chars().any(|item| matches!(item, '\0'..='\u{8}' | '\u{b}'..='\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')) {
        return Err(io::Error::other("Task Scheduler paths must be valid XML text"));
    }
    Ok(value)
}

fn escape(value: &str) -> String {
    let mut text = String::new();
    for item in value.chars() {
        match item {
            '&' => text.push_str("&amp;"),
            '<' => text.push_str("&lt;"),
            '>' => text.push_str("&gt;"),
            '"' => text.push_str("&quot;"),
            '\'' => text.push_str("&apos;"),
            '\r' => text.push_str("&#13;"),
            '\n' => text.push_str("&#10;"),
            '\t' => text.push_str("&#9;"),
            _ => text.push(item),
        }
    }
    text
}

fn quote(value: &str) -> String {
    let mut text = String::from("\"");
    let mut slashes = 0;
    for item in value.chars() {
        match item {
            '\\' => slashes += 1,
            _ => {
                let count = if item == '"' {
                    slashes * 2 + 1
                } else {
                    slashes
                };
                text.extend(std::iter::repeat_n('\\', count));
                text.push(item);
                slashes = 0;
            }
        }
    }
    text.extend(std::iter::repeat_n('\\', slashes * 2));
    text.push('"');
    text
}

#[cfg(test)]
mod checks {
    use super::*;
    use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};

    #[test]
    fn arguments() {
        let program = r"C:\O'Brien & Sons\bagua.exe";
        let values = [
            "--config",
            r#"C:\with space\quote\"\\"#,
            "",
            "--socket",
            "é & <>",
            "serve",
            "--orphan",
        ];
        let mut command = Command::new(program);
        command.args(values);
        let line = format!("conhost.exe {}", super::arguments(&command).unwrap());
        let line: Vec<_> = line.encode_utf16().chain([0]).collect();
        let mut count = 0;
        let raw = unsafe { CommandLineToArgvW(line.as_ptr(), &mut count) };
        assert!(!raw.is_null());
        let args = unsafe { std::slice::from_raw_parts(raw, count as usize) };
        let actual: Vec<_> = args[1..]
            .iter()
            .map(|&pointer| unsafe {
                let len = (0..).find(|index| *pointer.add(*index) == 0).unwrap();
                String::from_utf16_lossy(std::slice::from_raw_parts(pointer, len))
            })
            .collect();
        unsafe { LocalFree(raw.cast()) };
        let mut expected = vec!["--headless", program];
        expected.extend(values);
        assert_eq!(actual, expected);
    }

    #[test]
    fn definition() {
        let mut command = Command::new(r"C:\O'Brien & Sons\bagua.exe");
        command.args(["--no-config", "--socket", "a & b", "serve", "--orphan"]);
        let text = xml(&command, Path::new(r"C:\O'Brien & Sons")).unwrap();
        let host = escape(host().unwrap().to_str().unwrap());
        assert!(text.contains(&format!("<Command>{host}</Command>")));
        assert!(text.contains(r"\conhost.exe</Command>"));
        assert!(text.contains(r"<WorkingDirectory>C:\O&apos;Brien &amp; Sons</WorkingDirectory>"));
        assert!(text.contains(
            "<Arguments>--headless &quot;C:\\O&apos;Brien &amp; Sons\\bagua.exe&quot; &quot;--no-config&quot; &quot;--socket&quot; &quot;a &amp; b&quot; &quot;serve&quot; &quot;--orphan&quot;</Arguments>"
        ));
        assert_eq!(escape("<>\"'&"), "&lt;&gt;&quot;&apos;&amp;");
    }
}
