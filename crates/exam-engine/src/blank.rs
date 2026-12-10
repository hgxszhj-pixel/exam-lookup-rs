//! blank(填空)题型判分 —— 对齐 Python 端已有口径。
//!
//! Python 端(`exam-lookup` webui 刷题页)已实现:无选项,`options`/`answerKeys`
//! 置空数组,答案按空位顺序写在 `answerText`;**同义写法用 `/` 分隔**;
//! 逐空输入、逐空判分。本模块是 Rust 端的对应实现(口径铁律:两端一致)。
//!
//! 归一化链(固定顺序,AC-2):trim → 全角转半角 → 英文转小写 → 连续空白折叠为单空格。

/// 归一化一个答案字符串。
///
/// 全角 ASCII 形式(`！`..=`～`,U+FF01..=U+FF5E)映射回半角;
/// 全角空格(U+3000)按普通空白折叠;英文统一小写;连续空白折叠为单空格。
pub fn normalize_answer(s: &str) -> String {
    let mut folded = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{3000}' => folded.push(' '),
            '\u{FF01}'..='\u{FF5E}' => folded.push((ch as u32 - 0xFEE0) as u8 as char),
            _ => folded.push(ch),
        }
    }
    folded
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 单空判分:`standard` 可含 `/` 分隔的同义写法,任一归一化后与用户答案相等即对。
pub fn blank_is_correct(standard: &str, user: &str) -> bool {
    let u = normalize_answer(user);
    if u.is_empty() {
        return false; // 空答案判错(AC-5),不视为异常
    }
    standard
        .split('/')
        .any(|alt| !alt.trim().is_empty() && normalize_answer(alt) == u)
}

/// 多空逐空判分:返回逐空对错布尔数组(AC-3)。
///
/// 用户输入缺失的空位判 `false`(不 panic、不报错);多余的用户输入忽略。
pub fn grade_blanks(standard: &[String], user: &[&str]) -> Vec<bool> {
    (0..standard.len())
        .map(|i| match user.get(i) {
            Some(u) => blank_is_correct(&standard[i], u),
            None => false,
        })
        .collect()
}

/// 全对才算整题对(AC-3:任一空错整题错)。
pub fn all_correct(per_blank: &[bool]) -> bool {
    !per_blank.is_empty() && per_blank.iter().all(|b| *b)
}

#[cfg(test)]
mod tests {
    //! AC-2 / AC-7:归一化链每一步 + 同义写法 + 多空 + 空答案。

    use super::*;

    #[test]
    fn normalize_trims_and_collapses_whitespace() {
        assert_eq!(normalize_answer("  20  kg  "), "20 kg");
        assert_eq!(normalize_answer("20\t\tkg"), "20 kg");
    }

    #[test]
    fn normalize_folds_fullwidth_to_halfwidth() {
        assert_eq!(normalize_answer("ＡＢＣ"), "abc");
        assert_eq!(normalize_answer("１２０"), "120");
        assert_eq!(normalize_answer("！"), "!");
        // 全角空格按空白折叠
        assert_eq!(normalize_answer("甲\u{3000}乙"), "甲 乙");
    }

    #[test]
    fn normalize_lowercases_latin() {
        assert_eq!(normalize_answer("TCP"), "tcp");
        assert_eq!(normalize_answer("ＴＣＰ"), "tcp");
    }

    #[test]
    fn normalize_keeps_cjk_verbatim() {
        assert_eq!(normalize_answer("核心密钥"), "核心密钥");
    }

    #[test]
    fn blank_is_correct_ignores_case_width_and_spaces() {
        // AC-2:大小写/全半角/首尾空白差异不影响判对
        assert!(blank_is_correct("20Kg", " ２０ｋｇ "));
        assert!(blank_is_correct("ＴＣＰ协议", "tcp协议"));
        // 但空格的有无是文本差异:折叠只合并连续空白,不发明相等
        assert!(!blank_is_correct("20kg", "20 kg"));
    }

    #[test]
    fn slash_in_content_is_known_synonym_collision() {
        // 已知限制(Python 同口径):`/` 永远是同义分隔符,答案内容里带 `/`
        // (如 "TCP/IP")会被劈成两个候选,逐字匹配会失败。
        // 两端口径必须一致 —— 这是口径选择,不是 bug;真有这类答案时
        // Python 端一样要改写成别的写法。此测试钉住现状,防止哪端单方面"修好"。
        assert!(!blank_is_correct("TCP/IP 协议", "TCP/IP 协议"));
    }

    #[test]
    fn blank_is_correct_supports_slash_synonyms() {
        // Python 口径:同义写法用 `/` 分隔
        assert!(blank_is_correct("核心密钥/主密钥", "主密钥"));
        assert!(!blank_is_correct("核心密钥/主密钥", "公钥"));
    }

    #[test]
    fn empty_user_answer_is_wrong_not_error() {
        // AC-5:空答案判错,不报错
        assert!(!blank_is_correct("20kg", ""));
        assert!(!blank_is_correct("20kg", "   "));
    }

    #[test]
    fn grade_blanks_per_empty_and_missing_input() {
        // AC-3:逐空独立;缺失空位判 false
        let std = vec!["甲".to_string(), "乙".to_string()];
        assert_eq!(grade_blanks(&std, &["甲", "乙"]), vec![true, true]);
        assert_eq!(grade_blanks(&std, &["甲", "丙"]), vec![true, false]);
        assert_eq!(grade_blanks(&std, &["甲"]), vec![true, false]);
        assert_eq!(grade_blanks(&std, &[]), vec![false, false]);
    }

    #[test]
    fn all_correct_requires_every_blank() {
        assert!(all_correct(&[true, true]));
        assert!(!all_correct(&[true, false]));
        assert!(!all_correct(&[]), "零空位不算对");
    }

    #[test]
    fn synonym_inside_trailing_slash_does_not_match_empty() {
        // 尾随 `/` 产生的空候选不参与匹配(避免「空串也算答案」)
        assert!(!blank_is_correct("20kg/", ""));
        assert!(blank_is_correct("20kg/", "20kg"));
    }
}
