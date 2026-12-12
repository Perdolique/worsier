use oxc_ast::ast::{
    ArrayAssignmentTarget, ArrayExpression, ArrayPattern, ExportFromDeclaration,
    ExportNamedDeclaration, ImportDeclaration, ObjectAssignmentTarget, ObjectExpression,
    ObjectPattern, Program, TSInterfaceBody, TSMappedType, TSTupleType, TSTypeLiteral, WithClause,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::{Kind, Token};
use oxc_span::Span;

use crate::{BracketSpacingConfig, BracketSpacingMode};

use super::{
    Edit, FormatError, brace_tokens, is_script_space, named_braces, source_slice, tokens_in_span,
};

pub(super) fn append_edits(
    source: &str,
    program: &Program<'_>,
    tokens: &[Token],
    config: BracketSpacingConfig,
    import_layout: bool,
    edits: &mut Vec<Edit>,
) -> Result<(), FormatError> {
    if config.curly == BracketSpacingMode::Off && config.square == BracketSpacingMode::Off {
        return Ok(());
    }
    let mut collector = BracketCollector {
        source,
        tokens,
        config,
        import_layout,
        edits: Vec::new(),
        error: None,
    };
    collector.visit_program(program);
    if let Some(error) = collector.error {
        return Err(error);
    }
    collector.edits.sort_by_key(|edit| (edit.start, edit.end));
    collector.edits.dedup_by_key(|edit| (edit.start, edit.end));
    if edits.is_empty() {
        *edits = collector.edits;
    } else {
        let mut start = 0;
        collector.edits.retain(|candidate| {
            while start < edits.len() && edits[start].end < candidate.start {
                start += 1;
            }
            !candidate.overlaps_from(&edits[start..])
        });
        if !collector.edits.is_empty() {
            edits.reserve_exact(collector.edits.len());
            edits.extend(collector.edits);
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }
    Ok(())
}

struct BracketCollector<'s> {
    source: &'s str,
    tokens: &'s [Token],
    config: BracketSpacingConfig,
    import_layout: bool,
    edits: Vec<Edit>,
    error: Option<FormatError>,
}

impl BracketCollector<'_> {
    fn record_exact(&mut self, span: Span, open: u8, close: u8, mode: BracketSpacingMode) {
        if mode == BracketSpacingMode::Off {
            return;
        }
        let bytes = &self.source.as_bytes()[span.start as usize..span.end as usize];
        if bytes.first() == Some(&open) && bytes.last() == Some(&close) {
            self.record(Span::new(span.start + 1, span.end - 1), mode);
        }
    }

    fn record(&mut self, interior: Span, mode: BracketSpacingMode) {
        if mode == BracketSpacingMode::Off || self.error.is_some() {
            return;
        }
        // A comment is content here. Only the whitespace touching the
        // delimiters can change, and record_gap preserves line breaks.
        let result = source_slice(self.source, interior).and_then(|text| {
            let from_first = text.trim_start_matches(is_script_space);
            if from_first.is_empty() {
                return self.record_gap(interior, mode, true);
            }
            let first = interior.end - u32::try_from(from_first.len()).unwrap();
            let last = interior.start
                + u32::try_from(text.trim_end_matches(is_script_space).len()).unwrap();
            self.record_gap(Span::new(interior.start, first), mode, false)?;
            self.record_gap(Span::new(last, interior.end), mode, false)
        });
        if let Err(error) = result {
            self.error = Some(error);
        }
    }

    fn record_gap(
        &mut self,
        gap: Span,
        mode: BracketSpacingMode,
        empty: bool,
    ) -> Result<(), FormatError> {
        let source = source_slice(self.source, gap)?;
        if !source.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            return Ok(());
        }
        let replacement = if empty || mode == BracketSpacingMode::Never {
            ""
        } else {
            " "
        };
        if source != replacement {
            self.edits.push(Edit {
                start: gap.start,
                end: gap.end,
                replacement: replacement.into(),
            });
        }
        Ok(())
    }
}

impl<'a> Visit<'a> for BracketCollector<'_> {
    fn visit_object_expression(&mut self, node: &ObjectExpression<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_object_expression(self, node);
    }

    fn visit_object_pattern(&mut self, node: &ObjectPattern<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_object_pattern(self, node);
    }

    fn visit_object_assignment_target(&mut self, node: &ObjectAssignmentTarget<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_object_assignment_target(self, node);
    }

    fn visit_ts_type_literal(&mut self, node: &TSTypeLiteral<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_ts_type_literal(self, node);
    }

    fn visit_ts_interface_body(&mut self, node: &TSInterfaceBody<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_ts_interface_body(self, node);
    }

    fn visit_ts_mapped_type(&mut self, node: &TSMappedType<'a>) {
        self.record_exact(node.span, b'{', b'}', self.config.curly);
        walk::walk_ts_mapped_type(self, node);
    }

    fn visit_array_expression(&mut self, node: &ArrayExpression<'a>) {
        self.record_exact(node.span, b'[', b']', self.config.square);
        walk::walk_array_expression(self, node);
    }

    fn visit_array_pattern(&mut self, node: &ArrayPattern<'a>) {
        self.record_exact(node.span, b'[', b']', self.config.square);
        walk::walk_array_pattern(self, node);
    }

    fn visit_array_assignment_target(&mut self, node: &ArrayAssignmentTarget<'a>) {
        self.record_exact(node.span, b'[', b']', self.config.square);
        walk::walk_array_assignment_target(self, node);
    }

    fn visit_ts_tuple_type(&mut self, node: &TSTupleType<'a>) {
        self.record_exact(node.span, b'[', b']', self.config.square);
        walk::walk_ts_tuple_type(self, node);
    }

    fn visit_import_declaration(&mut self, node: &ImportDeclaration<'a>) {
        if self.import_layout {
            return;
        }
        if let Some((open, close)) = named_braces(node, self.tokens) {
            self.record(Span::new(open.end, close.start), self.config.curly);
        }
        walk::walk_import_declaration(self, node);
    }

    fn visit_export_named_declaration(&mut self, node: &ExportNamedDeclaration<'a>) {
        if let Some((open, close)) = first_braces(self.tokens, node.span, None) {
            self.record(Span::new(open.end, close.start), self.config.curly);
        }
        walk::walk_export_named_declaration(self, node);
    }

    fn visit_export_from_declaration(&mut self, node: &ExportFromDeclaration<'a>) {
        if let Some((open, close)) =
            first_braces(self.tokens, node.span, Some(node.source.span.start))
        {
            self.record(Span::new(open.end, close.start), self.config.curly);
        }
        walk::walk_export_from_declaration(self, node);
    }

    fn visit_with_clause(&mut self, node: &WithClause<'a>) {
        if let Some((open, close)) = brace_tokens(self.tokens, node.span) {
            self.record(Span::new(open.end, close.start), self.config.curly);
        }
        walk::walk_with_clause(self, node);
    }
}

fn first_braces(tokens: &[Token], span: Span, before: Option<u32>) -> Option<(Span, Span)> {
    let mut tokens = tokens_in_span(tokens, span)
        .iter()
        .filter(|token| before.is_none_or(|end| token.end() <= end));
    let open = tokens.find(|token| token.kind() == Kind::LCurly)?.span();
    let close = tokens.find(|token| token.kind() == Kind::RCurly)?.span();
    Some((open, close))
}
