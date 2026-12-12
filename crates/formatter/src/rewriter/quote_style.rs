use oxc_ast::ast::{JSXAttributeValue, Program, StringLiteral};
use oxc_ast_visit::{Visit, VisitMut, walk};
use oxc_span::Span;

use crate::QuoteStyle;

use super::{FormatError, source_slice};

pub(super) struct QuoteRewrite {
    pub text: String,
    pub escaped_bytes: usize,
    shifts: Option<Vec<(u32, u32)>>,
}

pub(super) fn rewrite(
    source: &str,
    program: &Program<'_>,
    style: QuoteStyle,
) -> Result<Option<QuoteRewrite>, FormatError> {
    // Both changing delimiters and dropping redundant escapes need the other quote.
    let Some((target_quote, other_quote)) = quotes(style) else {
        return Ok(None);
    };
    if memchr::memchr(other_quote, source.as_bytes()).is_none() {
        return Ok(None);
    }

    let mut collector = QuoteCollector {
        source,
        target_quote,
        other_quote,
        extra: 0,
        last_directive: 0,
        spans: Vec::new(),
        error: None,
    };
    collector.visit_program(program);
    if let Some(error) = collector.error {
        return Err(error);
    }
    let mut spans = collector.spans;
    if spans.is_empty() {
        return Ok(None);
    }
    spans.sort_unstable_by_key(|&(start, _)| start);
    spans.dedup();
    let mut text = String::with_capacity(source.len() + collector.extra);
    let mut cursor = 0;
    let mut before_directive = false;
    let mut shift_count = 0;
    let mut escaped_bytes = 0;
    for index in 0..spans.len() {
        let (start, old_end) = spans[index];
        let start = start as usize;
        if start < cursor {
            return Err(FormatError::internal("source rewrite edits overlapped"));
        }
        let end = old_end as usize;
        text.push_str(&source[cursor..start]);
        let body = &source[start + 1..end - 1];
        // Escape changes can cancel out in the total length.
        let before = text.len();
        if !write_literal(&mut text, body, target_quote) {
            before_directive |= old_end <= collector.last_directive;
            let written = text.len() - before;
            if written != body.len() + 2
                && let Ok(new_end) = u32::try_from(text.len())
            {
                // Each literal moves at most one boundary. Reuse its slot after reading it.
                spans[shift_count] = (old_end, new_end);
                shift_count += 1;
            }
            if written > body.len() + 2 {
                // With one new escape Oxc can size the decoded string exactly.
                let single = written == body.len() + 3 && !body.as_bytes().contains(&b'\\');
                escaped_bytes += if single { body.len() } else { body.len() * 2 } + 8;
            }
        }
        cursor = end;
    }
    text.push_str(&source[cursor..]);
    // Directive verification uses both the old spans and the exact spelling.
    // Let Oxc report oversized input through its normal parse path. Its
    // 64-bit parser leaves 256 bytes at the top of the u32 offset range.
    let shifts = if before_directive || text.len() > (u32::MAX - 256) as usize {
        None
    } else {
        spans.truncate(shift_count);
        Some(spans)
    };
    Ok(Some(QuoteRewrite {
        text,
        escaped_bytes,
        shifts,
    }))
}

fn quotes(style: QuoteStyle) -> Option<(u8, u8)> {
    match style {
        QuoteStyle::Single => Some((b'\'', b'"')),
        QuoteStyle::Double => Some((b'"', b'\'')),
        QuoteStyle::Off => None,
    }
}

struct QuoteCollector<'s> {
    source: &'s str,
    target_quote: u8,
    other_quote: u8,
    extra: usize,
    last_directive: u32,
    spans: Vec<(u32, u32)>,
    error: Option<FormatError>,
}

impl QuoteCollector<'_> {
    fn record(&mut self, literal: &StringLiteral<'_>) {
        if self.error.is_some() {
            return;
        }
        match literal_body(self.source, literal.span) {
            Ok((quote, body)) => {
                if quote != self.target_quote {
                    // Each matching quote can add at most one backslash.
                    self.extra += memchr::memchr_iter(self.target_quote, body.as_bytes()).count();
                    self.spans.push((literal.span.start, literal.span.end));
                } else if body.as_bytes().contains(&b'\\')
                    && body.as_bytes().contains(&self.other_quote)
                    && next_escape_change(body, self.target_quote).is_some()
                {
                    self.spans.push((literal.span.start, literal.span.end));
                }
            }
            Err(error) => self.error = Some(error),
        }
    }
}

impl<'a> Visit<'a> for QuoteCollector<'_> {
    fn visit_directive(&mut self, directive: &oxc_ast::ast::Directive<'a>) {
        self.last_directive = self.last_directive.max(directive.span.end);
        walk::walk_directive(self, directive);
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.record(literal);
        walk::walk_string_literal(self, literal);
    }

    fn visit_jsx_attribute_value(&mut self, value: &JSXAttributeValue<'a>) {
        if !matches!(value, JSXAttributeValue::StringLiteral(_)) {
            walk::walk_jsx_attribute_value(self, value);
        }
    }
}

pub(super) fn canonical_span(
    source: &str,
    span: Span,
    style: QuoteStyle,
) -> Result<String, FormatError> {
    let (_, body) = literal_body(source, span)?;
    let Some((target_quote, _)) = quotes(style) else {
        return source_slice(source, span).map(ToOwned::to_owned);
    };
    let mut text = String::with_capacity(body.len() + 2);
    write_literal(&mut text, body, target_quote);
    Ok(text)
}

fn literal_body(source: &str, span: Span) -> Result<(u8, &str), FormatError> {
    let raw = source_slice(source, span)?;
    let bytes = raw.as_bytes();
    let Some(&original_quote @ (b'\'' | b'"')) = bytes.first() else {
        return Err(FormatError::internal(
            "string literal span did not start with a quote",
        ));
    };
    if bytes.last() != Some(&original_quote) || bytes.len() < 2 {
        return Err(FormatError::internal(
            "string literal span did not end with its opening quote",
        ));
    }
    Ok((original_quote, &raw[1..raw.len() - 1]))
}

fn next_escape_change(body: &str, target_quote: u8) -> Option<(usize, bool)> {
    let bytes = body.as_bytes();
    memchr::memchr2_iter(b'\'', b'"', bytes).find_map(|at| {
        let backslashes = bytes[..at]
            .iter()
            .rev()
            .take_while(|&&byte| byte == b'\\')
            .count();
        let needs_escape = bytes[at] == target_quote;
        (needs_escape != (backslashes % 2 == 1)).then_some((at, needs_escape))
    })
}

// Return whether the spelling between delimiters stayed the same.
fn write_literal(text: &mut String, mut body: &str, target_quote: u8) -> bool {
    let (escaped, other) = if target_quote == b'\'' {
        ("\\'", b'"')
    } else {
        ("\\\"", b'\'')
    };
    text.push(char::from(target_quote));
    let len = body.len();
    // Each search resumes just after a quote. No backslash can cross that boundary.
    loop {
        match body.as_bytes() {
            [first, ..] if *first == target_quote => {
                text.push_str(escaped);
                body = &body[1..];
            }
            [b'\\', second, ..] if *second == other => {
                text.push(char::from(other));
                body = &body[2..];
            }
            _ => {
                let Some((at, needs_escape)) = next_escape_change(body, target_quote) else {
                    break;
                };
                if needs_escape {
                    text.push_str(&body[..at]);
                    text.push_str(escaped);
                } else {
                    text.push_str(&body[..at - 1]);
                    text.push(char::from(other));
                }
                body = &body[at + 1..];
            }
        }
    }
    text.push_str(body);
    text.push(char::from(target_quote));
    len == body.len()
}

// A literal can move later spans. Each entry gives its old and new end.
// The visitor usually advances to the next change, but a parent span can
// end after many changes and the next visited child may start much earlier.
struct MoveSpans<'s> {
    shifts: &'s [(u32, u32)],
    next: usize,
}

impl MoveSpans<'_> {
    #[inline]
    fn offset(&mut self, pos: u32) -> u32 {
        if pos < self.shifts[0].0 {
            return pos;
        }
        let mut i = self.next;
        if let Some(&(old, _)) = self.shifts.get(i)
            && old <= pos
        {
            i += 1;
        }
        if i == 0
            || pos < self.shifts[i - 1].0
            || self.shifts.get(i).is_some_and(|&(old, _)| old <= pos)
        {
            i = self.shifts.partition_point(|&(old, _)| old <= pos);
        }
        self.next = i;
        let (old, new) = self.shifts[i - 1];
        new + (pos - old)
    }
}

impl VisitMut<'_> for MoveSpans<'_> {
    fn visit_span(&mut self, it: &mut Span) {
        it.start = self.offset(it.start);
        it.end = self.offset(it.end);
    }
}

impl QuoteRewrite {
    // Only the positions change. Layout reads the spelling from the mapped
    // text and uses token kinds and spans, never their original escape flags.
    pub(super) fn apply_to(&mut self, parsed: &mut super::ParsedScript<'_>) -> bool {
        let Some(shifts) = self.shifts.take() else {
            return false;
        };
        parsed.mapped_text = Some(std::mem::take(&mut self.text));
        if shifts.is_empty() {
            return true;
        }
        let mut map = MoveSpans {
            shifts: &shifts,
            next: 0,
        };
        map.visit_program(&mut parsed.program);
        // The AST visitor does not cover comments or their attachment points.
        for comment in &mut parsed.program.comments {
            map.visit_span(&mut comment.span);
            comment.attached_to = map.offset(comment.attached_to);
        }
        // Token endpoints increase monotonically. Walk the two sorted lists together.
        let mut pending = shifts.as_slice();
        let mut previous = (0, 0);
        let mut translate = |pos: u32| {
            while let [first, rest @ ..] = pending
                && first.0 <= pos
            {
                previous = *first;
                pending = rest;
            }
            previous.1 + (pos - previous.0)
        };
        let start = parsed
            .tokens
            .partition_point(|token| token.end() < shifts[0].0);
        for token in &mut parsed.tokens[start..] {
            token.set_span(Span::new(translate(token.start()), translate(token.end())));
        }
        parsed.arena_bytes += self.escaped_bytes;
        true
    }
}
