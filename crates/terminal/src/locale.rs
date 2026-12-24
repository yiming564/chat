use std::{env, sync::OnceLock};

fn chinese(locale: &str) -> bool {
    locale
        .split(['_', '-', '.', '@'])
        .next()
        .is_some_and(|s| s.eq_ignore_ascii_case("zh"))
}

fn language(mut get: impl FnMut(&str) -> Option<String>) -> bool {
    ["CHAT_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| get(key).filter(|s| !s.trim().is_empty()))
        .is_some_and(|s| chinese(s.trim()))
}

pub fn zh() -> bool {
    static ZH: OnceLock<bool> = OnceLock::new();
    *ZH.get_or_init(|| language(|key| env::var(key).ok()))
}

pub fn tr<'a>(english: &'a str, simplified: &'a str) -> &'a str {
    if zh() { simplified } else { english }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_precedence_and_fallback() {
        for (values, expected) in [
            (["", "", "", "zh_CN.UTF-8"], true),
            (["", "", "ZH-hans", "C"], true),
            (["", "C", "zh_CN", "zh_CN"], false),
            (["", "zh_CN.gb18030", "en_US", "en_US"], true),
            (["en", "zh_CN", "", ""], false),
            (["zh-CN", "C.UTF-8", "", ""], true),
            (["", "", "", "de_DE.UTF-8"], false),
        ] {
            let mut iter = values.into_iter().map(str::to_owned);
            assert_eq!(language(|_| iter.next()), expected);
        }
        assert!(!language(|_| None));
    }
}
