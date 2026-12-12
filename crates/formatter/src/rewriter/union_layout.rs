use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CommentPosition, JSDocNullableType, TSInterfaceDeclaration, TSType, TSTypeAliasDeclaration,
    TSUnionType,
};
use oxc_ast_visit::{
    Visit,
    walk::{
        walk_js_doc_nullable_type, walk_ts_interface_declaration, walk_ts_type_alias_declaration,
        walk_ts_union_type,
    },
};
use oxc_parser::Kind;
use oxc_span::{GetSpan, SourceType, Span};

use super::{
    Comment, Edit, ExpandedLayout, FormatError, LayoutIndents, LayoutPass, LineBreakIndex,
    ObjectLayout, ParentItem, ParsedScript, ResolvedConfig, StatementList, SwitchLayout, Token,
    TypeMemberSemicolonConfig, UnionLayoutMode, apply_nonempty_edits, comments_in_span,
    contains_line_break, continue_rewrite, detect_newline, parse_tokens, rewrite_after_quotes,
    source_slice, tokens_in_span,
};

#[derive(Debug)]
pub(super) struct UnionLayout {
    span: Span,
    pub prefix: Span,
    pub variants: Vec<Span>,
    pub layout_parent: Option<ExpandedLayout>,
    pub parent_item: Option<ParentItem>,
    object_variants: bool,
    can_expand: bool,
}

impl UnionLayout {
    pub(super) fn collect(
        source: &str,
        tokens: &[Token],
        union: &TSUnionType<'_>,
        layout_parent: Option<ExpandedLayout>,
        parent_item: Option<ParentItem>,
    ) -> Self {
        let previous = tokens.partition_point(|token| token.start() < union.span.start);
        let prefix_start = previous
            .checked_sub(1)
            .map_or(union.span.start, |index| tokens[index].end());
        // Oxc omits parenthesized type wrappers with preserve_parens disabled. Recover
        // their token boundaries so moving a separator cannot remove required grouping.
        let mut variants = union.types.iter().map(GetSpan::span).collect::<Vec<_>>();
        variants[0].start = tokens[previous..]
            .iter()
            .take_while(|token| token.end() <= union.span.end)
            .find(|token| token.kind() != Kind::Pipe)
            .unwrap()
            .start();
        for index in 0..union.types.len() - 1 {
            let previous = union.types[index].span();
            let next = union.types[index + 1].span();
            if source[previous.end as usize..next.start as usize]
                .trim_matches(super::is_script_space)
                == "|"
            {
                continue;
            }
            let gap = tokens_in_span(tokens, Span::new(previous.end, next.start));
            let separator = gap
                .iter()
                .position(|token| token.kind() == Kind::Pipe)
                .unwrap();
            variants[index].end = separator
                .checked_sub(1)
                .map_or(previous.end, |index| gap[index].end());
            variants[index + 1].start = gap.get(separator + 1).map_or(next.start, Token::start);
        }
        variants.last_mut().unwrap().end = union.span.end;
        Self {
            span: union.span,
            prefix: Span::new(prefix_start, variants[0].start),
            variants,
            layout_parent,
            parent_item,
            can_expand: true,
            object_variants: union
                .types
                .iter()
                .all(|variant| matches!(variant, TSType::TSTypeLiteral(_))),
        }
    }

    fn boundaries(&self) -> impl Iterator<Item = Span> + '_ {
        std::iter::once(self.prefix).chain(
            self.variants
                .windows(2)
                .map(|pair| Span::new(pair[0].end, pair[1].start)),
        )
    }
}

struct SyntaxCollector<'s> {
    source: &'s str,
    tokens: &'s [Token],
    unions: Vec<UnionLayout>,
    declaration_depth: usize,
    nullable_prefix: Option<u32>,
}

impl<'a> Visit<'a> for SyntaxCollector<'_> {
    fn visit_ts_type_alias_declaration(&mut self, declaration: &TSTypeAliasDeclaration<'a>) {
        self.declaration_depth += 1;
        walk_ts_type_alias_declaration(self, declaration);
        self.declaration_depth -= 1;
    }

    fn visit_ts_interface_declaration(&mut self, declaration: &TSInterfaceDeclaration<'a>) {
        self.declaration_depth += 1;
        walk_ts_interface_declaration(self, declaration);
        self.declaration_depth -= 1;
    }

    fn visit_js_doc_nullable_type(&mut self, ty: &JSDocNullableType<'a>) {
        let previous = self.nullable_prefix;
        if !ty.postfix {
            self.nullable_prefix = Some(ty.span.start + 1);
        }
        walk_js_doc_nullable_type(self, ty);
        self.nullable_prefix = previous;
    }

    fn visit_ts_union_type(&mut self, union: &TSUnionType<'a>) {
        // Children come first so their final multiline shape is known to their parent.
        walk_ts_union_type(self, union);
        if self.declaration_depth > 0 && union.types.len() >= 2 {
            let mut layout = UnionLayout::collect(self.source, self.tokens, union, None, None);
            // A pipe directly after a prefix '?' makes it an unknown type in Oxc.
            // Parentheses and conditional types have their own prefix boundaries.
            layout.can_expand = Some(layout.prefix.start) != self.nullable_prefix;
            self.unions.push(layout);
        }
    }
}

fn syntax(parsed: &ParsedScript<'_>) -> Vec<UnionLayout> {
    let mut collector = SyntaxCollector {
        source: parsed.source(),
        tokens: &parsed.tokens,
        unions: Vec::new(),
        declaration_depth: 0,
        nullable_prefix: None,
    };
    collector.visit_program(&parsed.program);
    collector.unions
}

fn protected_token_boundaries(
    parsed: &ParsedScript<'_>,
    lines: &LineBreakIndex,
) -> Result<Vec<u32>, FormatError> {
    let mut boundaries = Vec::new();
    for &line in &parsed.directives()?.protected {
        let first = parsed.tokens.partition_point(|token| token.start() < line);
        for token in &parsed.tokens[first..] {
            if lines.line_start(token.start()) != line {
                break;
            }
            boundaries.push(token.start());
            // A union prefix starts at the previous token's end. Protect that
            // boundary too, so a union cannot move onto a directive's target line.
            boundaries.push(token.end());
        }
    }
    Ok(boundaries)
}

fn is_protected(union: &UnionLayout, protected: &[u32]) -> bool {
    let index = protected.partition_point(|start| *start < union.prefix.start);
    protected
        .get(index)
        .is_some_and(|start| *start < union.span.end)
}

/// Normalizes union boundaries before collecting parent shapes. A collapsed union must not
/// leave its former multiline flag on a call, object property, or class field.
fn flat_edits(
    source: &str,
    parsed: &ParsedScript<'_>,
    unions: &[UnionLayout],
    mode: UnionLayoutMode,
) -> Result<Vec<Edit>, FormatError> {
    let lines = parsed.lines();
    let protected = protected_token_boundaries(parsed, lines)?;
    let mut edits = Vec::new();
    // Link each removed line break to the next one. Compress the path after
    // a lookup so nested unions can skip the same group of breaks in one go.
    let offsets = &lines.offsets;
    let mut next = (0..=u32::try_from(offsets.len()).unwrap()).collect::<Vec<_>>();
    let first = |start| offsets.partition_point(|offset| *offset < start);
    for union in unions {
        if (mode == UnionLayoutMode::Auto && union.object_variants)
            || is_protected(union, &protected)
            || !parsed.program.comments.is_empty()
                && union
                    .boundaries()
                    .any(|span| !comments_in_span(&parsed.program.comments, span).is_empty())
        {
            continue;
        }
        if lines.contains(union.span)
            && union.variants.iter().any(|variant| {
                let start = first(variant.start);
                let mut index = start;
                while next[index] as usize != index {
                    index = next[index] as usize;
                }
                next[start] = next[index];
                offsets
                    .get(index)
                    .is_some_and(|offset| *offset < variant.end)
            })
        {
            continue;
        }
        for (index, boundary) in union.boundaries().enumerate() {
            if let Some(replacement) = inline_boundary(source, boundary, index)? {
                let start = first(boundary.start);
                if offsets
                    .get(start)
                    .is_some_and(|offset| *offset < boundary.end)
                {
                    let end = first(boundary.end);
                    next[start..end].fill(u32::try_from(end).unwrap());
                }
                edits.push(Edit {
                    start: boundary.start,
                    end: boundary.end,
                    replacement: replacement.into(),
                });
            }
        }
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
    Ok(edits)
}

fn inline_boundary(
    source: &str,
    boundary: Span,
    index: usize,
) -> Result<Option<&'static str>, FormatError> {
    let original = source_slice(source, boundary)?;
    if index > 0 {
        return Ok((original != " | ").then_some(" | "));
    }
    if !contains_line_break(original) && !original.contains('|') {
        return Ok(None);
    }
    let previous = source
        .get(..boundary.start as usize)
        .and_then(|prefix| prefix.chars().next_back());
    Ok(Some(if matches!(previous, Some('(' | '[' | '<')) {
        ""
    } else {
        " "
    }))
}

fn rewrite_object_chains(
    source: &str,
    parsed: &ParsedScript<'_>,
    unions: &[UnionLayout],
) -> Result<Option<String>, FormatError> {
    if !unions.iter().any(|union| union.object_variants) {
        return Ok(None);
    }
    let lines = parsed.lines();
    let protected = protected_token_boundaries(parsed, lines)?;
    let comments = &parsed.program.comments;
    let mut edits = Vec::new();
    let mut indents = BTreeMap::new();
    // Outer variants move first; inner chains then compose their relative shift
    // with that move instead of producing overlapping indentation edits.
    for union in unions.iter().rev() {
        if !union.object_variants || is_protected(union, &protected) {
            continue;
        }
        for (index, boundary) in union.boundaries().enumerate() {
            let commented = !comments_in_span(comments, boundary).is_empty();
            let base_at = if commented && lines.contains(boundary) {
                union.variants[index].start
            } else {
                boundary.start
            };
            let base = effective_indent(source, lines, &mut indents, base_at);
            rebase_variant(
                source,
                parsed,
                lines,
                &mut indents,
                union.variants[index],
                &base,
            );
            if !commented && let Some(replacement) = inline_boundary(source, boundary, index)? {
                edits.push(Edit {
                    start: boundary.start,
                    end: boundary.end,
                    replacement: replacement.into(),
                });
            }
        }
    }
    edits.sort_by_key(|edit| edit.start);
    let mut indent_edits = Vec::new();
    for (start, replacement) in indents {
        let original = source[start as usize..].trim_start_matches([' ', '\t']);
        let end = u32::try_from(source.len() - original.len()).unwrap();
        if source_slice(source, Span::new(start, end))? == replacement {
            continue;
        }
        // A joined boundary already owns any indentation on the line it removes.
        let next = edits.partition_point(|edit| edit.end < start);
        if edits.get(next).is_some_and(|edit| edit.start <= end) {
            continue;
        }
        indent_edits.push(Edit {
            start,
            end,
            replacement: replacement.into(),
        });
    }
    edits.extend(indent_edits);
    edits.sort_by_key(|edit| edit.start);
    apply_nonempty_edits(source, &edits)
}

fn effective_indent(
    source: &str,
    lines: &LineBreakIndex,
    indents: &mut BTreeMap<u32, String>,
    offset: u32,
) -> String {
    let start = lines.line_start(offset);
    indents
        .entry(start)
        .or_insert_with(|| {
            source[start as usize..]
                .chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .collect()
        })
        .clone()
}

fn rebase_variant(
    source: &str,
    parsed: &ParsedScript<'_>,
    lines: &LineBreakIndex,
    indents: &mut BTreeMap<u32, String>,
    variant: Span,
    base: &str,
) {
    let previous = effective_indent(source, lines, indents, variant.start);
    if previous == base {
        return;
    }
    let first = lines
        .offsets
        .partition_point(|offset| *offset < variant.start);
    for &offset in &lines.offsets[first..] {
        let start = offset + 1;
        if start >= variant.end {
            break;
        }
        if source
            .as_bytes()
            .get(start as usize)
            .is_some_and(|byte| matches!(byte, b'\r' | b'\n'))
        {
            continue;
        }
        let token = parsed.tokens.partition_point(|token| token.end() <= start);
        let comment = parsed
            .program
            .comments
            .partition_point(|comment| comment.span.end <= start);
        if parsed
            .tokens
            .get(token)
            .is_some_and(|token| token.start() < start)
            || parsed
                .program
                .comments
                .get(comment)
                .is_some_and(|comment| comment.span.start < start)
        {
            continue;
        }
        let indent = effective_indent(source, lines, indents, start);
        if let Some(relative) = indent.strip_prefix(&previous) {
            indents.insert(start, format!("{base}{relative}"));
        }
    }
    indents.insert(lines.line_start(variant.start), base.to_owned());
}

fn expansions(
    source: &str,
    parsed: &ParsedScript<'_>,
    unions: &[UnionLayout],
    mode: UnionLayoutMode,
    width: u32,
) -> Result<HashSet<u32>, FormatError> {
    let lines = parsed.lines();
    let protected = protected_token_boundaries(parsed, lines)?;
    if mode == UnionLayoutMode::Always {
        return Ok(unions
            .iter()
            .filter(|union| union.can_expand && !is_protected(union, &protected))
            .map(|union| union.span.start)
            .collect());
    }
    let mut last_width = None;
    let mut selected = HashSet::new();
    for union in unions {
        if !union.can_expand || is_protected(union, &protected) {
            continue;
        }
        if mode == UnionLayoutMode::Auto && union.object_variants {
            continue;
        }
        let (start, end) = lines.line_bounds(union.prefix.start);
        let end = end.map_or(source.len(), |offset| offset as usize);
        // A multiline child already crosses this line end. Otherwise an
        // inline child uses the same full line width as its parent.
        if end < union.span.end as usize {
            selected.insert(union.span.start);
            continue;
        }
        let line = &source[start as usize..end];
        let limit = width as usize;
        // A Unicode scalar takes between one and four UTF-8 bytes.
        if line.len() <= limit {
            continue;
        }
        let too_wide = if line.len() > limit.saturating_mul(4) {
            true
        } else if let Some((line_start, too_wide)) = last_width
            && line_start == start
        {
            too_wide
        } else {
            let too_wide = line.chars().count() > limit;
            last_width = Some((start, too_wide));
            too_wide
        };
        if too_wide {
            selected.insert(union.span.start);
        }
    }
    Ok(selected)
}

// A layout transaction first removes collapsible union breaks, then measures the text
// produced by the other rules. Object chains join before width-based unions are selected
// to participate in the ordinary layout cascade.
// If that cascade unfolds a containing list, repeat the transaction using its final position;
// this lets auto collapse a union that fits after the parent moved to its own line.
pub(super) fn rewrite(
    source: &str,
    parsed: &ParsedScript<'_>,
    source_type: SourceType,
    newline_hint: Option<&'static str>,
    config: &ResolvedConfig,
    type_semicolons: TypeMemberSemicolonConfig,
    mut verify_output: impl FnMut(&super::Program<'_>),
) -> Result<Option<String>, FormatError> {
    let layout = Layout {
        source_type,
        newline: detect_newline(source, newline_hint),
        config,
        type_semicolons,
    };
    let unions = if source_type.is_typescript()
        && config.union_layout() != UnionLayoutMode::Off
        && memchr::memchr(b'|', source.as_bytes()).is_some()
    {
        syntax(parsed)
    } else {
        Vec::new()
    };
    if unions.is_empty() {
        let mut reflow = false;
        let output = layout.render(
            source,
            parsed,
            LayoutPass::Final {
                verify: &mut verify_output,
                reflow: &mut reflow,
            },
        )?;
        let Some(text) = output else {
            return Ok(None);
        };
        if !reflow {
            return Ok(Some(text));
        }
        if text == source {
            return Ok(None);
        }
        // Removing a spaced terminator can expose trailing whitespace or a standalone comment.
        return converge(source, text, None, |current, _| {
            let allocator = parsed.reparse_allocator(current);
            let parsed = parse_tokens(&allocator, current, source_type)?;
            let next = layout
                .render(current, &parsed, LayoutPass::Base)?
                .filter(|text| text != current);
            if next.is_none() {
                verify_output(&parsed.program);
            }
            Ok(next)
        })
        .map(Some);
    }
    let mut previous_base = None;
    let mut stable = false;
    let Some(current) = layout.transaction(
        source,
        parsed,
        &unions,
        &mut previous_base,
        Some(&mut |output| {
            stable = true;
            verify_output(output);
        }),
    )?
    else {
        return Ok(None);
    };
    if stable {
        return Ok(Some(current));
    }

    converge(source, current, previous_base, |current, previous_base| {
        let allocator = parsed.reparse_allocator(current);
        let parsed = parse_tokens(&allocator, current, source_type)?;
        let unions = syntax(&parsed);
        let next = layout.transaction(current, &parsed, &unions, previous_base, None)?;
        if next.is_none() {
            verify_output(&parsed.program);
        }
        Ok(next)
    })
    .map(Some)
}

struct PreviousBase {
    text: String,
    unchanged: bool,
}

fn converge(
    source: &str,
    mut current: String,
    mut previous_base: Option<PreviousBase>,
    mut advance: impl FnMut(&str, &mut Option<PreviousBase>) -> Result<Option<String>, FormatError>,
) -> Result<String, FormatError> {
    // Brent's algorithm keeps one exact checkpoint. Move old text into it
    // after exponentially growing intervals instead of saving every revision.
    let mut checkpoint = Cow::Borrowed(source);
    let mut interval = 1_usize;
    let mut distance = 1;
    loop {
        if current == checkpoint {
            return Err(FormatError::internal("union layout did not converge"));
        }
        let Some(next) = advance(&current, &mut previous_base)? else {
            return Ok(current);
        };
        if distance == interval {
            let Some(doubled) = interval.checked_mul(2) else {
                // The two positions advance independently.
                return converge_without_counter(current, next, |text| advance(text, &mut None));
            };
            checkpoint = Cow::Owned(current);
            interval = doubled;
            distance = 0;
        }
        current = next;
        distance += 1;
    }
}

// Use two moving positions if Brent's checkpoint interval ever outgrows usize.
fn converge_without_counter(
    mut slow: String,
    mut fast: String,
    mut advance: impl FnMut(&str) -> Result<Option<String>, FormatError>,
) -> Result<String, FormatError> {
    while slow != fast {
        let Some(next_slow) = advance(&slow)? else {
            return Ok(slow);
        };
        slow = next_slow;
        for _ in 0..2 {
            let Some(next_fast) = advance(&fast)? else {
                return Ok(fast);
            };
            fast = next_fast;
        }
    }
    Err(FormatError::internal("union layout did not converge"))
}

struct Layout<'a> {
    source_type: SourceType,
    newline: &'static str,
    config: &'a ResolvedConfig,
    type_semicolons: TypeMemberSemicolonConfig,
}

impl Layout<'_> {
    fn render(
        &self,
        source: &str,
        parsed: &ParsedScript<'_>,
        pass: LayoutPass<'_>,
    ) -> Result<Option<String>, FormatError> {
        rewrite_after_quotes(
            source,
            parsed,
            self.source_type,
            Some(self.newline),
            self.config,
            self.type_semicolons,
            pass,
        )
    }

    fn expand(
        &self,
        text: &str,
        layout: &ParsedScript<'_>,
        unions: &[UnionLayout],
    ) -> Result<Option<String>, FormatError> {
        let joined = if self.config.union_layout() == UnionLayoutMode::Auto {
            rewrite_object_chains(text, layout, unions)?
        } else {
            None
        };
        let joined_changed = joined.is_some();
        continue_rewrite(
            text,
            layout,
            self.source_type,
            joined,
            true,
            |source, parsed| {
                let new_unions;
                let unions = if joined_changed {
                    new_unions = syntax(parsed);
                    &new_unions
                } else {
                    unions
                };
                let selected = expansions(
                    source,
                    parsed,
                    unions,
                    self.config.union_layout(),
                    self.config.line_width(),
                )?;
                if selected.is_empty() {
                    return Ok(None);
                }
                self.render(source, parsed, LayoutPass::Expand(&selected))
            },
        )
    }

    // Collapsing a top-level alias can also remove a blank line before the
    // next alias. That gap cannot change the measured width of either line.
    fn only_alias_gaps(&self, parsed: &ParsedScript<'_>, text: &str) -> bool {
        let source = parsed.source();
        if source.len() <= text.len()
            || self.config.type_alias_spacing() != super::StatementSpacingMode::Separate
            || !parsed
                .directives()
                .is_ok_and(|lines| lines.protected.is_empty())
        {
            return false;
        }
        let mut start = 0;
        let mut rest = text;
        for pair in parsed.program.body.windows(2) {
            let [
                super::Statement::TSTypeAliasDeclaration(left),
                super::Statement::TSTypeAliasDeclaration(right),
            ] = pair
            else {
                continue;
            };
            let end = left.span.end as usize;
            let next = right.span.start as usize;
            if left.declare
                || right.declare
                || &source[end..next] != super::line_separator(self.newline, true)
            {
                continue;
            }
            let Some(after) = rest
                .strip_prefix(&source[start..end])
                .and_then(|s| s.strip_prefix(self.newline))
            else {
                return false;
            };
            rest = after.strip_prefix(self.newline).unwrap_or(after);
            start = next;
        }
        rest == &source[start..]
    }

    fn transaction(
        &self,
        source: &str,
        parsed: &ParsedScript<'_>,
        unions: &[UnionLayout],
        previous_base: &mut Option<PreviousBase>,
        finish: Option<&mut dyn FnMut(&super::Program<'_>)>,
    ) -> Result<Option<String>, FormatError> {
        let edits = flat_edits(source, parsed, unions, self.config.union_layout())?;
        let flat = apply_nonempty_edits(source, &edits)?;
        let flat_text = flat.as_deref().unwrap_or(source);
        // If the other rules left this exact input alone last time, we know
        // both the base and its expansion without parsing the flat text again.
        if previous_base
            .as_ref()
            .is_some_and(|base| base.unchanged && base.text == flat_text)
        {
            return Ok(None);
        }
        let mut allocator = Allocator::default();
        let mut intermediate;
        let mut layout = parsed;
        if let Some(text) = &flat {
            allocator = parsed.reparse_allocator(text);
            intermediate = parse_tokens(&allocator, text, self.source_type)?;
            layout = &intermediate;
        }
        let rewritten = self
            .render(flat_text, layout, LayoutPass::Base)?
            .filter(|text| text != flat_text);

        // Applying the same union decisions to an identical base reproduces source.
        let text = rewritten.as_deref().unwrap_or(flat_text);
        if previous_base.as_ref().is_some_and(|base| base.text == text) {
            return Ok(None);
        }
        // Re-expansion recomputes these gaps. Only finish here if it
        // reconstructs the exact original bytes without another parse.
        if flat.is_some() && rewritten.is_some() && self.only_alias_gaps(layout, text) {
            let flat_unions = syntax(layout);
            if !flat_unions.iter().any(|u| u.object_variants)
                && let Ok(Some(expanded)) = self.expand(flat_text, layout, &flat_unions)
                && expanded == source
            {
                return Ok(None);
            }
        }
        // Keep at most one intermediate parse and reuse it while its text is current.
        let new_unions;
        let unions = if text == source {
            layout = parsed;
            unions
        } else {
            if rewritten.is_some() {
                if flat.is_some() && text.len() <= flat_text.len() {
                    allocator.reset();
                } else {
                    allocator = parsed.reparse_allocator(text);
                }
                intermediate = parse_tokens(&allocator, text, self.source_type)?;
                layout = &intermediate;
            }
            new_unions = syntax(layout);
            &new_unions
        };
        let output = self.expand(text, layout, unions)?;
        // When expansion produced no further edits we still hold the parse
        // of the result. Prove the next transaction is a no-op before dropping it.
        if output.is_none()
            && text != source
            && let Some(finish) = finish
            && flat_edits(text, layout, unions, self.config.union_layout())?.is_empty()
            && (rewritten.is_none()
                || self
                    .render(text, layout, LayoutPass::Base)?
                    .is_none_or(|next| next == text))
        {
            finish(&layout.program);
        }
        let unchanged = rewritten.is_none();
        let base = rewritten.or(flat);
        let output = if output.is_some() {
            *previous_base = Some(PreviousBase {
                text: base.unwrap_or_else(|| source.to_owned()),
                unchanged,
            });
            output
        } else {
            *previous_base = None;
            base
        };
        Ok(output.filter(|output| output != source))
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "union indentation uses the shared parent layout graph"
)]
pub(super) fn append_edits(
    source: &str,
    comments: &[Comment],
    newline: &str,
    lists: &[StatementList],
    switches: &[SwitchLayout],
    objects: &[ObjectLayout],
    indents: &mut LayoutIndents<'_>,
    edits: &mut Vec<Edit>,
) -> Result<(), FormatError> {
    for (index, union) in indents.unions.iter().enumerate() {
        let base = indents.union_base_indent(source, lists, switches, objects, index);
        for boundary in union.boundaries() {
            let replacement = expanded_boundary(source, comments, boundary, newline, &base)?;
            if source_slice(source, boundary)? != replacement {
                edits.push(Edit {
                    start: boundary.start,
                    end: boundary.end,
                    replacement,
                });
            }
        }
    }
    Ok(())
}

fn expanded_boundary(
    source: &str,
    comments: &[Comment],
    span: Span,
    newline: &str,
    base: &str,
) -> Result<Cow<'static, str>, FormatError> {
    let boundary_comments = comments_in_span(comments, span);
    if boundary_comments.is_empty() {
        return Ok(match (newline, base) {
            ("\n", "") => Cow::Borrowed("\n  | "),
            ("\r\n", "") => Cow::Borrowed("\r\n  | "),
            ("\n", "  ") => Cow::Borrowed("\n    | "),
            ("\r\n", "  ") => Cow::Borrowed("\r\n    | "),
            _ => Cow::Owned(format!("{newline}{base}  | ")),
        });
    }
    // Keep raw comment text and every existing line break. Move only the separator and
    // same-line padding, preserving whether a comment belongs to either neighboring variant.
    let first_leading = boundary_comments
        .iter()
        .find(|comment| comment.position == CommentPosition::Leading);
    let last = boundary_comments.last().unwrap();
    let suffix = source_slice(source, Span::new(last.span.end, span.end))?;
    if let Some(leading) = first_leading
        && !contains_line_break(suffix)
    {
        let before = without_pipe(
            source,
            Span::new(span.start, leading.span.start),
            boundary_comments,
        )?;
        let after = without_pipe(
            source,
            Span::new(leading.span.start, span.end),
            boundary_comments,
        )?;
        let before = before.trim_end_matches([' ', '\t']);
        let separator = if contains_line_break(before) {
            ""
        } else {
            newline
        };
        return Ok(Cow::Owned(format!("{before}{separator}{base}  | {after}")));
    }
    let raw = without_pipe(source, span, boundary_comments)?;
    let raw = raw.trim_end_matches([' ', '\t']);
    let separator = if raw.ends_with(['\n', '\r']) {
        ""
    } else {
        newline
    };
    Ok(Cow::Owned(format!("{raw}{separator}{base}  | ")))
}

fn without_pipe(source: &str, span: Span, comments: &[Comment]) -> Result<String, FormatError> {
    let text = source_slice(source, span)?;
    let mut output = String::with_capacity(text.len());
    let mut padding = String::new();
    let mut comment_index = 0;
    for (offset, character) in text.char_indices() {
        let position = span.start as usize + offset;
        while comments
            .get(comment_index)
            .is_some_and(|comment| comment.span.end as usize <= position)
        {
            comment_index += 1;
        }
        let inside_comment = comments
            .get(comment_index)
            .is_some_and(|comment| comment.span.start as usize <= position);
        if !inside_comment && character == '|' {
            continue;
        }
        if !inside_comment && matches!(character, ' ' | '\t') {
            padding.push(character);
            continue;
        }
        if inside_comment || !matches!(character, '\n' | '\r') {
            output.push_str(&padding);
        }
        padding.clear();
        output.push(character);
    }
    output.push_str(&padding);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::rewriter::{
        LEADING_INDENT_PREFIX_BYTES, LINE_START_INDEX_QUERIES, RAW_INDENT_PREFIX_BYTES,
    };

    #[test]
    fn convergence_retains_the_fixed_point_and_rejects_a_cycle() {
        let mut passes = 0;
        let output = super::converge("raw", "partial".to_owned(), None, |current, _| {
            passes += 1;
            Ok((current == "partial").then(|| "formatted".to_owned()))
        })
        .unwrap();
        assert_eq!(output, "formatted");
        assert_eq!(passes, 2);

        let mut cycle_passes = 0;
        let error = super::converge("raw", "first".to_owned(), None, |current, _| {
            cycle_passes += 1;
            assert!(
                cycle_passes <= 16,
                "failed to detect the three-state layout cycle"
            );
            let next = match current {
                "first" => "second",
                "second" => "third",
                "third" => "first",
                unexpected => panic!("unexpected layout: {unexpected}"),
            };
            Ok(Some(next.to_owned()))
        })
        .unwrap_err();
        assert!(matches!(
            error,
            FormatError::Internal { message } if message == "union layout did not converge"
        ));
    }

    #[test]
    fn object_chain_indentation_work_is_bounded() {
        for count in [8, 256] {
            let source = format!(
                "type U =\n [{}]",
                vec!["{ a: A } | { b: B }"; count].join(", ")
            );
            let config = crate::resolve_config(
                serde_json::from_value(serde_json::json!({
                    "lineWidth": source.len() * 2,
                    "rules": { "typeLiteralLayout": "off" }
                }))
                .unwrap(),
            )
            .unwrap();
            LEADING_INDENT_PREFIX_BYTES.set(0);
            RAW_INDENT_PREFIX_BYTES.set(0);
            assert!(
                crate::format_text(std::path::Path::new("sample.ts"), &source, &config)
                    .unwrap()
                    .is_none()
            );
            let scanned = LEADING_INDENT_PREFIX_BYTES.get() + RAW_INDENT_PREFIX_BYTES.get();
            assert!(
                scanned <= source.len() * 4,
                "read {scanned} prefix bytes for {} source bytes",
                source.len()
            );
        }
    }

    #[test]
    fn flattens_nested_variants_only_when_all_their_breaks_are_removed() {
        for (source, expected) in [
            (
                "type T =\n | Box<\n | X\r\n | Y>\n | Z",
                "type T = Box<X | Y> | Z",
            ),
            (
                "type T =\n | Box<\n | X\n | Y\n>\n | Z",
                "type T =\n | Box<X | Y\n>\n | Z",
            ),
        ] {
            let allocator = Allocator::default();
            let parsed = parse_tokens(&allocator, source, SourceType::ts()).unwrap();
            let edits =
                flat_edits(source, &parsed, &syntax(&parsed), UnionLayoutMode::Auto).unwrap();
            assert_eq!(
                apply_nonempty_edits(source, &edits).unwrap().as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn directive_protection_queries_stay_linear_for_nested_unions() {
        let depth = 16;
        let mut source = String::from("// @ts-expect-error\ntype Ignored = Missing\ntype U = ");
        source.push_str(&"A | Box<".repeat(depth));
        source.push_str("{\n");
        for index in 0..256 {
            writeln!(source, "  p{index}: number").unwrap();
        }
        source.push('}');
        source.push_str(&">".repeat(depth));
        let allocator = Allocator::default();
        let parsed = parse_tokens(&allocator, &source, SourceType::ts()).unwrap();
        let unions = syntax(&parsed);
        assert_eq!(unions.len(), depth);
        let query_budget = parsed.tokens.len() * 2;

        LINE_START_INDEX_QUERIES.set(0);
        assert!(
            flat_edits(&source, &parsed, &unions, UnionLayoutMode::Auto)
                .unwrap()
                .is_empty()
        );
        let queries = LINE_START_INDEX_QUERIES.get();
        assert!(
            queries <= query_budget,
            "flattening used {queries} line queries; linear budget: {query_budget}"
        );

        LINE_START_INDEX_QUERIES.set(0);
        let selected = expansions(&source, &parsed, &unions, UnionLayoutMode::Auto, 120).unwrap();
        assert_eq!(selected.len(), depth);
        let queries = LINE_START_INDEX_QUERIES.get();
        assert!(
            queries <= query_budget,
            "selection used {queries} line queries; linear budget: {query_budget}"
        );
    }
}
