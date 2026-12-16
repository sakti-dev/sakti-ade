use std::{env, fs, path::PathBuf, process::Command, str};

// The rounded Powerline separators and a Nerd Font folder symbol.
const PROMPT_GLYPHS: &str = "spacing=100:charset=e0b4 e0b6 f024b";

pub(super) fn detect() -> Option<String> {
    let pattern = format!(":{PROMPT_GLYPHS}");
    let output = Command::new("fc-list")
        .args([&pattern, "-f", "%{family}\\n"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let fonts = str::from_utf8(&output.stdout).ok()?;
    if let Some(installed) = kitty_font().and_then(|family| matching_family(fonts, &family)) {
        return Some(installed.into());
    }
    let pattern = format!("monospace:{PROMPT_GLYPHS}");
    let matched = Command::new("fc-match")
        .args(["-f", "%{family[0]}", &pattern])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    matched
        .as_deref()
        .and_then(|family| matching_family(fonts, family))
        .or_else(|| {
            fonts
                .lines()
                .filter_map(|line| line.split(',').next())
                .min()
        })
        .map(str::to_owned)
}

fn matching_family<'a>(fonts: &'a str, requested: &str) -> Option<&'a str> {
    fonts.lines().find_map(|line| {
        let mut families = line.split(',');
        let primary = families.next()?;
        (primary.eq_ignore_ascii_case(requested)
            || families.any(|alias| alias.eq_ignore_ascii_case(requested)))
        .then_some(primary)
    })
}

fn kitty_font() -> Option<String> {
    let config_dir = env::var_os("KITTY_CONFIG_DIRECTORY")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_CONFIG_HOME").map(|path| PathBuf::from(path).join("kitty")))
        .or_else(|| env::home_dir().map(|home| home.join(".config/kitty")))?;
    let config = fs::read_to_string(config_dir.join("kitty.conf")).ok()?;
    config.lines().rev().find_map(|line| {
        let (key, value) = line.trim().split_once(char::is_whitespace)?;
        if key != "font_family" {
            return None;
        }
        let value = value.trim();
        let family = match value.strip_prefix("family=\"") {
            Some(quoted) => quoted.split_once('"')?.0,
            None => value,
        };
        (!family.is_empty()).then(|| family.to_owned())
    })
}
