//! Translation prompting, context window and output sanitising.
//!
//! The LLM worker is a generic text generator; everything language-specific is
//! here so it is testable and identical on every platform.
//!
//! Rules enforced by the prompt and checked on the output:
//! * only the current line is translated (context is for understanding only),
//! * subject, negation and tense are preserved, nothing is invented,
//! * no notes, explanations, quotes, labels or reasoning in the subtitle.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::lang::TargetLanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStyle {
    /// ChatML with an empty think block: Qwen3 / Qwen3.5 non-thinking mode.
    ChatMlNoThink,
}

/// Universal Japanese streaming and video terms (creator-agnostic).
/// Creator-specific names, catchphrases, and game terms belong in the user's
/// local glossary so KikoeLive works equally well for any Japanese creator.
const BASE_GLOSSARY: &str = "スパチャ = superchat; 配信 = stream; コラボ = collab; 先輩 = senpai; 切り抜き = clip; メンバーシップ = membership";

pub const MAX_GLOSSARY_ENTRIES: usize = 40;
pub const MAX_GLOSSARY_FIELD_CHARS: usize = 64;
/// Hard cap on user glossary text injected into a single prompt so even a full
/// 40 x 64-char glossary can never overflow `n_ctx = 1024`.
pub const MAX_PROMPT_GLOSSARY_CHARS: usize = 160;
const CTX_LIMIT_TOKENS: usize = 1024;
const DIRECT_PREFIX_BUDGET_TOKENS: usize = 490;
const ASSISTED_PREFIX_BUDGET_TOKENS: usize = 590;
const SUFFIX_OVERHEAD_TOKENS: usize = 36;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlossaryScope {
    #[default]
    Both,
    En,
    Es,
}

impl GlossaryScope {
    pub fn applies_to(self, target: TargetLanguage) -> bool {
        match self {
            GlossaryScope::Both => true,
            GlossaryScope::En => target == TargetLanguage::En,
            GlossaryScope::Es => target == TargetLanguage::Es,
        }
    }
}

/// A user-defined Japanese -> target-language term (creator name, catchphrase,
/// game term, etc.) stored locally and applied live to translation prompts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
    pub source: String,
    pub target: String,
    /// Which target language(s) receive this term (`both` for proper names, or `en`/`es`).
    #[serde(default)]
    pub lang: GlossaryScope,
}

fn clean_glossary_field(raw: &str) -> String {
    let mut s = raw.to_string();
    for tok in ["<|im_start|>", "<|im_end|>", "<|endoftext|>", "<think>", "</think>"] {
        s = s.replace(tok, " ");
    }
    let cleaned: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | ';' | '=' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_GLOSSARY_FIELD_CHARS)
        .collect()
}

/// Sanitize, deduplicate (by `(source, lang)`), and bound user glossary entries
/// so untrusted input cannot inject prompt structure.
pub fn sanitize_glossary(entries: &[GlossaryEntry]) -> Vec<GlossaryEntry> {
    let mut out: Vec<GlossaryEntry> = Vec::new();
    for e in entries {
        let source = clean_glossary_field(&e.source);
        let target = clean_glossary_field(&e.target);
        if source.is_empty() || target.is_empty() {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|x| x.source == source && x.lang == e.lang) {
            existing.target = target;
        } else if out.len() < MAX_GLOSSARY_ENTRIES {
            out.push(GlossaryEntry { source, target, lang: e.lang });
        }
    }
    out
}

/// Conservative upper bound on tokens used by mixed Japanese/Latin text so we
/// always reserve enough room in `n_ctx = 1024` for context, line, draft, and output.
fn conservative_tokens(s: &str) -> usize {
    // Non-ASCII (CJK) can take ~1.5 tokens/char worst case; ASCII ~0.5 tokens/char.
    let mut halves = 0usize;
    for c in s.chars() {
        halves += if c.is_ascii() { 1 } else { 3 };
    }
    halves.div_ceil(2)
}

fn glossary_char_budget(assisted: bool, context: &[String], line: &str, draft: Option<&str>, max_tokens: u32) -> usize {
    let prefix = if assisted { ASSISTED_PREFIX_BUDGET_TOKENS } else { DIRECT_PREFIX_BUDGET_TOKENS };
    let used = prefix
        + SUFFIX_OVERHEAD_TOKENS
        + max_tokens as usize
        + 8
        + context.iter().map(|c| conservative_tokens(c) + 2).sum::<usize>()
        + conservative_tokens(line)
        + draft.map_or(0, |d| conservative_tokens(d) + 6);
    let free_tokens = CTX_LIMIT_TOKENS.saturating_sub(used);
    // Reserve ~1.5 tokens per glossary character worst case.
    let max_chars = (free_tokens * 2) / 3;
    max_chars.min(MAX_PROMPT_GLOSSARY_CHARS)
}

/// Select only user glossary entries relevant to `lang` that actually appear in
/// `context` or `line`, capped to `char_budget` so `n_ctx = 1024` never overflows.
fn matched_glossary_line(
    user: &[GlossaryEntry],
    lang: TargetLanguage,
    context: &[String],
    line: &str,
    char_budget: usize,
) -> String {
    if char_budget == 0 {
        return String::new();
    }
    let clean = sanitize_glossary(user);
    if clean.is_empty() {
        return String::new();
    }
    let mut haystack = line.to_lowercase();
    for c in context {
        haystack.push('\n');
        haystack.push_str(&c.to_lowercase());
    }
    // Prefer language-specific overrides over `Both` when the same `source` exists for both.
    let mut matched: Vec<GlossaryEntry> = Vec::new();
    for e in clean.into_iter().filter(|e| e.lang.applies_to(lang)) {
        if !haystack.contains(&e.source.to_lowercase()) {
            continue;
        }
        if let Some(pos) = matched.iter().position(|m| m.source == e.source) {
            if e.lang != GlossaryScope::Both {
                matched[pos] = e;
            }
        } else {
            matched.push(e);
        }
    }
    let mut out = String::new();
    let mut used = 0usize;
    for e in matched {
        let piece = format!("{} = {}", e.source, e.target);
        let sep = if out.is_empty() { 0 } else { 2 };
        let piece_chars = piece.chars().count();
        if used + sep + piece_chars > char_budget {
            break;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(&piece);
        used += sep + piece_chars;
    }
    out
}

/// How a target language is produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Japanese -> target in one step.
    Direct,
    /// Japanese -> English draft, then Japanese (+ English draft as a hint) -> target.
    /// The Japanese line stays the source of truth; see EVIDENCE.md for why this
    /// is used for Spanish.
    EnglishAssisted,
}

fn system_prompt(lang: TargetLanguage, assisted: bool) -> String {
    let (target, style) = match lang {
        TargetLanguage::En => ("English", "Natural, casual English, short enough to read as a subtitle."),
        TargetLanguage::Es => (
            "Spanish",
            "Natural, casual, neutral Latin American Spanish (use tú/ustedes, never vosotros), short enough to read as a subtitle. \
Use correct Spanish forms, especially negative commands (¡No te preocupes!, ¡No me dejen solo!).",
        ),
    };
    let draft = if assisted {
        "\nThe user message also contains \"English draft:\", a machine translation of the same line that may contain mistakes. \
The Japanese line is the source of truth: use the draft only to help you understand it, and follow the Japanese wherever they disagree."
    } else {
        ""
    };
    format!(
        "You translate live Japanese speech from streams and videos (creators, VTubers, gaming) into {target} subtitles.\n\
Translate ONLY the text after \"Line:\". Lines under \"Context:\" were said just before; use them only to understand the line and never translate or repeat them.{draft}\n\
Rules:\n\
- Keep the exact meaning: who does what, negation (ない, ません, じゃない, ず, わけじゃない), questions, and tense.\n\
- Japanese often leaves the subject out. In a stream it is usually the speaker (\"I\"); use \"you\" or \"he/she\" only when the line says so or clearly addresses someone.\n\
- Keep every person, place, object, number and name that the line mentions; never replace one with something else.\n\
- Translate set phrases and interjections by their meaning, not word by word (e.g. マジで？ = \"Seriously?\", なるほど = \"I see\").\n\
- Do not add information, explanations, notes, or reactions that are not in the line.\n\
- If the line is an unfinished fragment, translate it as a fragment.\n\
- {style}\n\
- Speakers sometimes refer to themselves in the third person by name; keep the name, do not turn it into \"I\".\n\
- Names and terms: {BASE_GLOSSARY}.\n\
Output only the {target} subtitle on a single line."
    )
}

/// (Japanese user turn, English answer). Creator-agnostic and deliberately
/// different from every line in eval/corpus so evaluation is not contaminated.
const EXAMPLES_EN: [(&str, &str); 5] = [
    ("Line: 今日はマイクラやるよ！", "We're playing Minecraft today!"),
    ("Context:\nこのボス、強くない？\nLine: いや、そんなの聞いてないって。", "No way, nobody told me about that."),
    ("Line: え、誰も来てないの？", "Wait, nobody's here?"),
    ("Line: 昨日ちょっと寝坊しちゃった。", "I overslept a little yesterday."),
    ("Line: うわっ！", "Whoa!"),
];

/// Spanish places the short exclamation before the calm declarative turn so the
/// 4B model does not suffer recency-bias bleed of leading "¡" or "¡Uy!" into
/// neutral lines (measured in EVIDENCE.md §2.2 / §2.4 / §10).
const EXAMPLES_ES: [(&str, &str); 5] = [
    ("Line: 今日はマイクラやるよ！", "¡Hoy jugamos Minecraft!"),
    ("Context:\nこのボス、強くない？\nLine: いや、そんなの聞いてないって。", "No, nadie me dijo nada de eso."),
    ("Line: え、誰も来てないの？", "¿Eh, no vino nadie?"),
    ("Line: うわっ！", "¡Uy!"),
    ("Line: 昨日ちょっと寝坊しちゃった。", "Ayer me dormí un poco."),
];

fn examples_for(lang: TargetLanguage) -> &'static [(&'static str, &'static str)] {
    match lang {
        TargetLanguage::En => &EXAMPLES_EN,
        TargetLanguage::Es => &EXAMPLES_ES,
    }
}

pub fn user_message(context: &[String], line: &str) -> String {
    user_message_with_glossary(context, line, "")
}

fn user_message_with_glossary(context: &[String], line: &str, matched_terms: &str) -> String {
    let mut s = String::new();
    if !matched_terms.is_empty() {
        s.push_str("Glossary (use these exact terms): ");
        s.push_str(matched_terms);
        s.push('\n');
    }
    if !context.is_empty() {
        s.push_str("Context:\n");
        for c in context {
            s.push_str(c);
            s.push('\n');
        }
    }
    s.push_str("Line: ");
    s.push_str(line);
    s
}

/// A rendered prompt split into the language-constant prefix (cacheable by the
/// worker) and the per-line suffix.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenderedPrompt {
    pub prefix: String,
    pub suffix: String,
    pub max_tokens: u32,
}

impl RenderedPrompt {
    pub fn full(&self) -> String {
        format!("{}{}", self.prefix, self.suffix)
    }
}

fn max_output_tokens(line: &str) -> u32 {
    (line.chars().count() as u32 * 3).clamp(24, 160)
}

fn chatml(system: String, turns: Vec<(String, String)>, user: String, line: &str) -> RenderedPrompt {
    let mut prefix = format!("<|im_start|>system\n{system}<|im_end|>\n");
    for (u, a) in turns {
        prefix.push_str(&format!("<|im_start|>user\n{u}<|im_end|>\n<|im_start|>assistant\n{a}<|im_end|>\n"));
    }
    let suffix = format!("<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n");
    RenderedPrompt { prefix, suffix, max_tokens: max_output_tokens(line) }
}

/// Direct Japanese -> `lang` prompt using only the universal streaming glossary.
pub fn render_prompt(style: PromptStyle, lang: TargetLanguage, context: &[String], line: &str) -> RenderedPrompt {
    render_prompt_with_glossary(style, lang, context, line, &[])
}

/// Direct Japanese -> `lang` prompt with optional user-defined glossary entries.
pub fn render_prompt_with_glossary(
    style: PromptStyle,
    lang: TargetLanguage,
    context: &[String],
    line: &str,
    glossary: &[GlossaryEntry],
) -> RenderedPrompt {
    match style {
        PromptStyle::ChatMlNoThink => {
            let turns = examples_for(lang).iter().map(|(u, a)| ((*u).to_string(), (*a).to_string())).collect();
            let budget = glossary_char_budget(false, context, line, None, max_output_tokens(line));
            let matched = matched_glossary_line(glossary, lang, context, line, budget);
            chatml(system_prompt(lang, false), turns, user_message_with_glossary(context, line, &matched), line)
        }
    }
}

/// Japanese (+ English draft) -> `lang` prompt for [`Route::EnglishAssisted`].
pub fn render_assisted_prompt(style: PromptStyle, lang: TargetLanguage, context: &[String], line: &str, draft: &str) -> RenderedPrompt {
    render_assisted_prompt_with_glossary(style, lang, context, line, draft, &[])
}

/// Japanese (+ English draft) -> `lang` prompt with optional user-defined glossary entries.
pub fn render_assisted_prompt_with_glossary(
    style: PromptStyle,
    lang: TargetLanguage,
    context: &[String],
    line: &str,
    draft: &str,
    glossary: &[GlossaryEntry],
) -> RenderedPrompt {
    match style {
        PromptStyle::ChatMlNoThink => {
            let turns = examples_for(lang)
                .iter()
                .map(|(u, a)| {
                    let en = EXAMPLES_EN.iter().find(|(eu, _)| eu == u).map(|(_, ea)| *ea).unwrap_or(a);
                    (format!("{u}\nEnglish draft: {en}"), (*a).to_string())
                })
                .collect();
            let budget = glossary_char_budget(true, context, line, Some(draft), max_output_tokens(line));
            let matched = matched_glossary_line(glossary, lang, context, line, budget);
            chatml(
                system_prompt(lang, true),
                turns,
                format!("{}\nEnglish draft: {draft}", user_message_with_glossary(context, line, &matched)),
                line,
            )
        }
    }
}

/// Strings that end generation for ChatML models.
pub fn stop_strings(style: PromptStyle) -> Vec<String> {
    match style {
        PromptStyle::ChatMlNoThink => vec!["<|im_end|>".into(), "<|im_start|>".into(), "\nLine:".into()],
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SanitizeIssue {
    Empty,
    ReasoningLeak,
    UntranslatedJapanese,
    Commentary,
    /// The model answered with one of the few-shot example outputs instead of translating.
    ExampleEcho,
    /// Far too short for the source line (e.g. a long sentence rendered as "Whoa!").
    TooShort,
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | // hiragana + katakana
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | // kanji
        0xFF66..=0xFF9D)
}

const LABELS: &[&str] = &[
    "line:", "translation:", "english:", "spanish:", "español:", "espanol:", "subtitle:", "subtítulo:",
    "traducción:", "traduccion:", "output:", "answer:", "respuesta:",
];

/// Clean raw model output into a single subtitle line.
pub fn sanitize_output(raw: &str) -> Result<String, SanitizeIssue> {
    let mut s = raw.to_string();
    // Remove complete think blocks; an unterminated one means reasoning leaked.
    while let Some(start) = s.find("<think>") {
        match s[start..].find("</think>") {
            Some(end) => s.replace_range(start..start + end + "</think>".len(), ""),
            None => return Err(SanitizeIssue::ReasoningLeak),
        }
    }
    if s.contains("</think>") {
        // reasoning before a closing tag without an opening one
        s = s.rsplit("</think>").next().unwrap_or("").to_string();
    }
    for tok in ["<|im_end|>", "<|im_start|>", "<|endoftext|>"] {
        s = s.replace(tok, "\n");
    }
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    let mut line = line;
    loop {
        let lower = line.to_lowercase();
        let Some(label) = LABELS.iter().find(|l| lower.starts_with(**l)) else { break };
        line = line[label.len()..].trim_start().to_string();
    }
    let lower = line.to_lowercase();
    if lower.starts_with("note") || lower.starts_with("nota") || lower.starts_with("(note") || lower.starts_with("(nota") {
        return Err(SanitizeIssue::Commentary);
    }
    // Drop a trailing translator's note in parentheses.
    if let Some(open) = line.rfind(" (") {
        let tail = line[open..].to_lowercase();
        if line.ends_with(')')
            && ["note", "lit.", "literally", "meaning", "nota", "literalmente", "significa"].iter().any(|k| tail.contains(k))
        {
            line.truncate(open);
        }
    }
    let quotes: &[(char, char)] = &[('"', '"'), ('“', '”'), ('「', '」'), ('\'', '\''), ('«', '»')];
    for (o, c) in quotes {
        if line.chars().count() >= 2 && line.starts_with(*o) && line.ends_with(*c) {
            line = line[o.len_utf8()..line.len() - c.len_utf8()].trim().to_string();
        }
    }
    let mut line = line.trim().to_string();
    // Fix stray unpaired Spanish opening marks (e.g. "¡Pensé que podía ir.")
    // observed in 4B model outputs without altering valid paired ¡...! / ¿...? spans.
    if line.starts_with('¡') && !line.contains('!') {
        line = line.trim_start_matches('¡').trim_start().to_string();
    }
    if line.starts_with('¿') && !line.contains('?') {
        line = line.trim_start_matches('¿').trim_start().to_string();
    }
    if line.is_empty() {
        return Err(SanitizeIssue::Empty);
    }
    let letters = line.chars().filter(|c| c.is_alphabetic()).count().max(1);
    let cjk = line.chars().filter(|c| is_cjk(*c)).count();
    if cjk >= 3 && cjk * 10 > letters * 3 {
        return Err(SanitizeIssue::UntranslatedJapanese);
    }
    Ok(line)
}

/// Reject outputs that cannot be a translation of `ja` even though they are
/// well-formed: an echo of a few-shot answer, or a drastically truncated line.
/// (Observed: a 84-character FLEURS sentence translated as "¡Uy!".)
pub fn check_plausible(ja: &str, out: &str) -> Result<(), SanitizeIssue> {
    let src_chars = ja.chars().filter(|c| !c.is_whitespace()).count();
    let norm = |s: &str| s.trim().trim_end_matches(['.', '!', '?', '¡', '¿']).to_lowercase();
    // Short interjections legitimately share answers with examples ("Whoa!").
    let echoed = src_chars >= 8
        && EXAMPLES_EN.iter().chain(EXAMPLES_ES.iter()).any(|(u, ans)| {
            let example_line = u.rsplit("Line: ").next().unwrap_or("");
            example_line != ja && norm(out) == norm(ans)
        });
    if echoed {
        return Err(SanitizeIssue::ExampleEcho);
    }
    let out_letters = out.chars().filter(|c| c.is_alphanumeric()).count();
    if src_chars >= 16 && out_letters * 2 < src_chars {
        return Err(SanitizeIssue::TooShort);
    }
    Ok(())
}

/// Recent Japanese lines used as context for the next translation.
/// Lines are pushed as soon as ASR produces them (possibly ahead of translation),
/// so selection only takes lines that ended before the current one started.
pub struct ContextWindow {
    lines: VecDeque<(u64, String)>,
    max_lines: usize,
    max_gap_ms: u64,
}

const CONTEXT_KEEP: usize = 8;

impl ContextWindow {
    pub fn new(max_lines: usize, max_gap_ms: u64) -> Self {
        Self { lines: VecDeque::new(), max_lines, max_gap_ms }
    }

    /// Context for a line whose voiced audio starts at `start_ms` (stream time).
    pub fn context_for(&self, start_ms: u64) -> Vec<String> {
        let eligible: Vec<&(u64, String)> = self
            .lines
            .iter()
            .filter(|(end, _)| *end <= start_ms && start_ms - *end <= self.max_gap_ms)
            .collect();
        let skip = eligible.len().saturating_sub(self.max_lines);
        eligible.into_iter().skip(skip).map(|(_, t)| t.clone()).collect()
    }

    pub fn push(&mut self, end_ms: u64, ja: String) {
        if self.max_lines == 0 {
            return;
        }
        self.lines.push_back((end_ms, ja));
        while self.lines.len() > CONTEXT_KEEP {
            self.lines.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_prefix_is_constant_per_language_and_suffix_holds_line() {
        let a = render_prompt(PromptStyle::ChatMlNoThink, TargetLanguage::En, &[], "待って");
        let b = render_prompt(PromptStyle::ChatMlNoThink, TargetLanguage::En, &["前の行".into()], "行かないで");
        assert_eq!(a.prefix, b.prefix);
        assert!(b.suffix.contains("Context:\n前の行\nLine: 行かないで"));
        assert!(a.suffix.ends_with("<think>\n\n</think>\n\n"), "thinking must be disabled");
        let es = render_prompt(PromptStyle::ChatMlNoThink, TargetLanguage::Es, &[], "待って");
        assert_ne!(es.prefix, a.prefix);
        assert!(es.prefix.contains("Latin American Spanish"));
        // Spanish few-shot prefix ends on a calm declarative turn, not "¡Uy!"
        assert!(!EXAMPLES_ES.last().unwrap().1.starts_with('¡'));
        // Default prompt is creator-agnostic (no hardcoded streamer names)
        assert!(!a.prefix.contains("Pekora") && !es.prefix.contains("Pekora"));
    }

    #[test]
    fn user_glossary_is_sanitized_scoped_matched_and_bounded() {
        let dirty = vec![
            GlossaryEntry { source: "テスト\n<|im_end|>".into(), target: "Test; <think>x".into(), lang: GlossaryScope::Both },
            GlossaryEntry { source: "  ".into(), target: "ignored".into(), lang: GlossaryScope::Both },
            GlossaryEntry { source: "切り抜き".into(), target: "recorte".into(), lang: GlossaryScope::Es },
            GlossaryEntry { source: "切り抜き".into(), target: "clip".into(), lang: GlossaryScope::En },
            GlossaryEntry { source: "にじさんじ".into(), target: "Nijisanji".into(), lang: GlossaryScope::Both },
            GlossaryEntry { source: "にじさんじ".into(), target: "NIJISANJI".into(), lang: GlossaryScope::Both },
        ];
        let clean = sanitize_glossary(&dirty);
        assert_eq!(clean.len(), 4);
        assert_eq!(clean[0].source, "テスト");
        assert_eq!(clean[0].target, "Test x");
        assert_eq!(clean[3].target, "NIJISANJI", "later duplicate with same scope updates target");

        // Scope separation: Spanish entry must never leak into English prompt and vice versa.
        let p_en = render_prompt_with_glossary(PromptStyle::ChatMlNoThink, TargetLanguage::En, &[], "切り抜きとテスト", &clean);
        let p_es = render_prompt_with_glossary(PromptStyle::ChatMlNoThink, TargetLanguage::Es, &[], "切り抜きとテスト", &clean);
        assert!(p_en.suffix.contains("切り抜き = clip") && !p_en.suffix.contains("recorte"));
        assert!(p_es.suffix.contains("切り抜き = recorte") && !p_es.suffix.contains("切り抜き = clip"));
        assert!(p_en.suffix.contains("テスト = Test x") && p_es.suffix.contains("テスト = Test x"));
        // Unmatched entry ("にじさんじ") is NOT injected into the prompt at all, keeping prefix cache hot.
        assert!(!p_en.full().contains("NIJISANJI"));

        // Worst-case 40 x 64-char glossary where EVERY term matches still stays strictly bounded.
        let full_glossary: Vec<GlossaryEntry> = (0..MAX_GLOSSARY_ENTRIES)
            .map(|i| GlossaryEntry {
                source: format!("語{i:02}"),
                target: "X".repeat(MAX_GLOSSARY_FIELD_CHARS),
                lang: GlossaryScope::Both,
            })
            .collect();
        let line: String = (0..MAX_GLOSSARY_ENTRIES).map(|i| format!("語{i:02}")).collect();
        let bounded = render_prompt_with_glossary(PromptStyle::ChatMlNoThink, TargetLanguage::En, &[], &line, &full_glossary);
        let gloss_line = bounded.suffix.lines().find(|l| l.starts_with("Glossary (use these exact terms): ")).unwrap();
        assert!(gloss_line.chars().count() <= "Glossary (use these exact terms): ".len() + MAX_PROMPT_GLOSSARY_CHARS);

        // Under extreme context + assisted draft load, glossary budget shrinks automatically to protect n_ctx = 1024.
        let huge_ctx = vec!["あ".repeat(120), "い".repeat(120)];
        let huge_draft = "a ".repeat(80);
        let assisted = render_assisted_prompt_with_glossary(
            PromptStyle::ChatMlNoThink,
            TargetLanguage::Es,
            &huge_ctx,
            &line,
            &huge_draft,
            &full_glossary,
        );
        assert!(!assisted.suffix.contains("Glossary (use these exact terms): "));
    }

    #[test]
    fn assisted_prompt_keeps_japanese_as_source_and_draft_in_suffix() {
        let p = render_assisted_prompt(PromptStyle::ChatMlNoThink, TargetLanguage::Es, &[], "行かないで", "Don't go");
        assert!(p.prefix.contains("source of truth"));
        assert!(p.suffix.contains("Line: 行かないで
English draft: Don't go"));
        let q = render_assisted_prompt(PromptStyle::ChatMlNoThink, TargetLanguage::Es, &[], "待って", "Wait");
        assert_eq!(p.prefix, q.prefix, "assisted prefix must be cacheable");
    }

    #[test]
    fn sanitize_strips_reasoning_labels_quotes_and_notes() {
        assert_eq!(sanitize_output("<think>\nhmm\n</think>\n\nI won't go.").unwrap(), "I won't go.");
        assert_eq!(sanitize_output("Translation: \"Don't laugh!\"").unwrap(), "Don't laugh!");
        assert_eq!(sanitize_output("Wait, nobody's here? (Note: literally 'nobody came')").unwrap(), "Wait, nobody's here?");
        assert_eq!(sanitize_output("No lo sabía.\nNota: el hablante...").unwrap(), "No lo sabía.");
        assert_eq!(sanitize_output("<think>unfinished reasoning"), Err(SanitizeIssue::ReasoningLeak));
        assert_eq!(sanitize_output("Note: this is a greeting"), Err(SanitizeIssue::Commentary));
        assert_eq!(sanitize_output("   \n "), Err(SanitizeIssue::Empty));
        assert_eq!(sanitize_output("全然怖くないし"), Err(SanitizeIssue::UntranslatedJapanese));
        // unpaired leading Spanish opening marks are stripped cleanly; paired ones stay intact
        assert_eq!(sanitize_output("¡Pensé que podía ir.").unwrap(), "Pensé que podía ir.");
        assert_eq!(sanitize_output("¿No sé por qué.").unwrap(), "No sé por qué.");
        assert_eq!(sanitize_output("¡No te preocupes!").unwrap(), "¡No te preocupes!");
        assert_eq!(sanitize_output("¿Quién dijo eso?").unwrap(), "¿Quién dijo eso?");
        // a single kanji name inside an English line is acceptable
        assert_eq!(sanitize_output("That's Pekora's (ぺこら) fault").unwrap(), "That's Pekora's (ぺこら) fault");
    }

    #[test]
    fn implausible_outputs_are_rejected() {
        let long = "彼女がこの結論に至ったのは、避妊薬が医学的に必要であると考えるよう促す多くの肯定的な意見や励ましが寄せられたためです。";
        assert_eq!(check_plausible(long, "¡Uy!"), Err(SanitizeIssue::ExampleEcho));
        assert_eq!(check_plausible(long, "She agreed."), Err(SanitizeIssue::TooShort));
        assert!(check_plausible("うわっ！", "Whoa!").is_ok(), "the example's own line may produce the example answer");
        assert!(check_plausible("やった！", "Yay!").is_ok(), "short lines may have short translations");
        assert!(check_plausible("うわあ！", "Whoa!").is_ok(), "an interjection may match an example answer");
        assert!(check_plausible("まだ行かないで、ちょっと待って。", "Don't go yet, wait a second.").is_ok());
    }

    #[test]
    fn context_window_is_bounded_and_age_limited() {
        let mut w = ContextWindow::new(2, 10_000);
        w.push(1_000, "一".into());
        w.push(2_000, "二".into());
        w.push(3_000, "三".into());
        assert_eq!(w.context_for(4_000), vec!["二".to_string(), "三".to_string()]);
        assert_eq!(w.context_for(12_500), vec!["三".to_string()]);
        assert!(w.context_for(60_000).is_empty());
    }

    #[test]
    fn context_never_includes_the_current_or_later_lines() {
        let mut w = ContextWindow::new(2, 10_000);
        w.push(1_000, "前".into());
        w.push(5_000, "今".into()); // the line being translated (ends at 5 s)
        w.push(7_000, "後".into()); // ASR ran ahead of translation
        // current line voiced from 3.5 s to 5 s
        assert_eq!(w.context_for(3_500), vec!["前".to_string()]);
    }
}
