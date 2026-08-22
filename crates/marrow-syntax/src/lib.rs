//! The Marrow syntax crate: lexing and parsing of `.mw` source into an AST,
//! plus the shared diagnostic surface the rest of the toolchain renders.
//!
//! The crate's surface is the AST (`ast`), the diagnostic types (`diagnostic`),
//! the token model (`token`), the canonical string- and bytes-literal decoders (`literal`),
//! and the public entry points `lex_source`/`parse_source`/`parse_expression`/
//! `parse_declaration_at`. Everything else (the lexer and the expression/declaration
//! parsers) is an internal carve of one pipeline.

mod ast;
mod diagnostic;
mod format;
mod lexer;
mod literal;
mod parse_decl;
mod parse_expr;
mod token;

pub use ast::{
    AliasDecl, Argument, ArmBinding, BinaryOp, Block, CheckedBind, Comment, CommentMarker,
    CommentPlacement, CompoundAssignOp, ConstDecl, Declaration, ElseIf, EnumDecl, EnumMember,
    EnumPayloadField, Expression, FieldDecl, ForBinding, ForName, FunctionDecl, GroupDecl,
    IdentityTypeExpr, IfConstBinding, IndexArg, IndexDecl, InterpolationPart, KeyParam,
    LiteralKind, LoopOrder, MatchArm, ModuleDecl, NameSegment, NominalDecl, ParamDecl,
    ParsedSource, RangeExpr, Recovery, ResourceDecl, ResourceMember, SavedRoot, SourceFile,
    Statement, StoreDecl, StructDecl, SupportSpelling, TestDecl, TraversalBound, TypeConstraint,
    TypeExpr, TypeParamDecl, UnaryOp, UseDecl, field_path_spelling, name_path_spelling, range_expr,
};
pub use diagnostic::{
    CompleteSyntaxDiagnostics, Diagnose, Diagnostic, DiagnosticReason, ExpectedSyntax,
    LexerDiagnosticReason, NonEmptyCompleteSyntaxDiagnostics, ObsoleteOperator,
    ParseDiagnosticReason, ReservedSyntax, SYNTAX_DIAGNOSTIC_COUNT_LIMIT,
    SYNTAX_DIAGNOSTIC_OWNED_BYTES_LIMIT, Severity, SourceSpan, SyntaxDiagnosticLimit,
    SyntaxDiagnosticSummary, SyntaxDiagnostics, UnsupportedSyntax,
};
pub use format::{
    FormatRefusal, check_format, format_declaration, format_expression, format_preserves_comments,
    format_source,
};
pub use lexer::lex_source;
pub use literal::{
    BytesLiteralError, StringLiteralError, decode_bytes_escapes, decode_bytes_literal,
    decode_interpolation_text, decode_string_escapes, decode_string_literal, encode_string_literal,
    push_string_escapes,
};
use marrow_codes::Code;
pub use marrow_codes::kind_for_code;
pub use token::{
    Keyword, LexedSource, LexicalClass, Token, TokenKind, duration_unit_forms,
    duration_unit_seconds, duration_unit_spellings, is_expression_callable_keyword,
    is_expression_path_segment_keyword, is_unfixed_duration_unit,
};

use parse_decl::DeclParser;

pub const PARSE_SYNTAX: &str = Code::ParseSyntax.as_str();

/// The maximum nesting depth the front end will structure before it stops and
/// reports [`NESTING_LIMIT`].
///
/// Four layers enforce it. The lexer reports the located finding when the brace
/// depth first exceeds the limit. The statement parser bounds its own descent by
/// counting frames, so a nest that opens no brace — a trailing clause takes a
/// single inline statement in place of a block — is refused at the same depth as
/// one that does. The declaration parser counts its nested member blocks (resource
/// groups, enum categories), which have no inline form. The expression parser
/// enforces it for token-level nesting (parentheses, unary and binary operands) on
/// a single line.
///
/// The AST — and every later walk over it — therefore stays bounded no matter how
/// deep or how long the source is, and deeper source fails closed with a located
/// diagnostic rather than overflowing the native stack. 256 follows the
/// Clang/rustc convention; it is fixed in v0.1, not configurable.
pub const NESTING_DEPTH_LIMIT: usize = 256;

/// Reported when source nests deeper than [`NESTING_DEPTH_LIMIT`]. It renders as
/// a `check`-kind diagnostic so it surfaces alongside the type-check findings the
/// operator already reads, even though the front end raises it.
pub const NESTING_LIMIT: &str = Code::CheckNestingLimit.as_str();

/// The heap [`parse_source`] allocates for one source byte, at the widest shape the
/// grammar admits.
///
/// **Declared, not measured.** The figure is a cap over every node family the parser
/// builds — the widest one decides it, so shrinking that family promotes the next —
/// plus the file's token slice and the statement capacity pass that sizes each statement
/// list. `marrow-compile`'s `no_node_family_exceeds_the_declared_source_byte_cap`
/// re-derives it from the representation and fails if this constant drifts from it or
/// if any family widens past it.
///
/// The cap sits above the derived maximum on purpose: one field added to one node
/// costs a review here rather than a re-derivation of every ceiling built on it.
///
/// It charges allocated capacity, not resident pages. Two things sit outside it: the
/// caller's source bytes, which the parser borrows, and per-allocation allocator
/// overhead. Every container slot is charged at the standard library's minimum non-zero
/// capacity, which is four elements rather than the two a doubling growth would suggest:
/// a container holding one element allocates four slots, and one element is the least a
/// node family's own spelling admits.
pub const MAX_PARSE_BYTES_PER_SOURCE_BYTE: usize = 552;

/// The heap [`parse_source`] allocates regardless of the file's length: the diagnostic
/// collector's two ceilings, the token slice's zero-width `Eof` sentinel, which is the
/// one token that covers no source byte, and the statement capacity pass's own working set,
/// which the nesting limit bounds rather than the source.
pub const MAX_PARSE_FIXED_BYTES: usize = 2 * SYNTAX_DIAGNOSTIC_COUNT_LIMIT * 256
    + 2 * SYNTAX_DIAGNOSTIC_OWNED_BYTES_LIMIT
    + size_of::<Token>()
    + MAX_STATEMENT_CAPACITY_BYTES;

/// What sizing a body's statement lists holds beyond its per-source-byte charge: an
/// open-region stack the nesting limit bounds, and the smallest non-zero capacity its
/// region vector takes. Published because it is part of [`MAX_PARSE_FIXED_BYTES`] and is
/// derived from a private frame this crate owns, so a caller accounting the fixed charge
/// consumes it rather than restating it.
pub const MAX_STATEMENT_CAPACITY_BYTES: usize = parse_decl::STATEMENT_CAPACITY_FIXED_BYTES;

/// The heap [`parse_source`] can allocate for a file of `source_bytes`.
///
/// Computable before the file is parsed, and before it is even read: the rate is a
/// constant of the representation and the length is known at capture. A caller with a
/// heap bound of its own can therefore refuse a file rather than materialize it and
/// discover the cost afterwards.
pub const fn max_parse_bytes(source_bytes: usize) -> usize {
    source_bytes * MAX_PARSE_BYTES_PER_SOURCE_BYTE + MAX_PARSE_FIXED_BYTES
}

/// The longest file [`max_parse_bytes`] keeps within `heap_bytes`, and zero when the
/// length-independent charge alone is over it.
///
/// The inverse of [`max_parse_bytes`], for a caller that owns a heap ceiling and wants
/// the length that fits it rather than the cost of a length it already has. A caller
/// deriving its admitted length this way narrows what it admits whenever the parsed
/// representation widens, without editing a length of its own.
pub const fn max_parse_length(heap_bytes: usize) -> usize {
    if heap_bytes < MAX_PARSE_FIXED_BYTES {
        return 0;
    }
    (heap_bytes - MAX_PARSE_FIXED_BYTES) / MAX_PARSE_BYTES_PER_SOURCE_BYTE
}

pub fn is_reserved_word(text: &str) -> bool {
    token::keyword(text).is_some()
}

pub fn parse_source(source: &str) -> ParsedSource {
    // One live collector per entry point: a scoped lexer sink borrow ends with
    // tokenization, then a parser sink borrows the same owner, and the
    // collector is finished exactly once into the bounded result.
    let mut collector = diagnostic::SyntaxDiagnosticCollector::new();
    let tokens = lexer::lex_tokens(source, collector.lexer_sink());
    let file = DeclParser::new(source, &tokens, collector.parser_sink()).parse();
    ParsedSource {
        file,
        diagnostics: collector.finish(),
    }
}

/// A declaration that carries a statement body: the two forms whose bodies are
/// lowered, and the two [`parse_declaration_at`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyDeclaration {
    Function(FunctionDecl),
    Test(TestDecl),
}

/// Where a declaration is, as the parse that structured it reported.
///
/// Two coordinates rather than one, because a declaration's `span` opens at column 1
/// of its header's physical line and is therefore shared by every declaration written
/// on that line, while `lead_byte` is the declaration's own. The span is what bounds
/// and places the reparse; the lead byte is what selects which declaration in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclarationRange {
    /// The declaration's header-through-body span. Its `line` is the reparse's line
    /// seed and its `end_byte` bounds the region read.
    pub span: SourceSpan,
    /// [`FunctionDecl::decl_start_byte`] / [`TestDecl::decl_start_byte`].
    pub lead_byte: usize,
}

/// Why a coordinate does not address one declaration of this source.
///
/// Distinct from a syntax diagnostic, which says the source is wrong. These say the
/// *coordinate* is wrong, so a caller that produced it from its own retained state
/// learns its state is stale rather than reporting the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclarationRangeRefusal {
    /// The span runs backwards, past the end of the source, or across a character
    /// boundary, or the lead byte falls outside it.
    Range,
    /// The span does not begin a physical line, or no token of it begins at the lead
    /// byte.
    Origin,
    /// The text from the lead byte is not exactly one `fn` or `test` declaration.
    Shape,
}

/// One declaration reparsed from a byte range, with the diagnostics that reparse
/// produced.
pub struct ParsedDeclaration {
    pub declaration: BodyDeclaration,
    pub diagnostics: SyntaxDiagnostics,
}

impl ParsedDeclaration {
    /// Whether the reparse produced any diagnostic. A caller reparsing a declaration
    /// its own earlier parse accepted reads this as staleness: the same bytes parsed
    /// cleanly once.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.summary().count() != 0
    }
}

/// Parse the one function or test declaration `source` holds at `at`.
///
/// The spans this returns are the source's own: the lines `at.span` covers are lexed
/// in the file's coordinates, so nothing is rebased afterwards and no span-bearing
/// node can be missed by a walk that does not know about it. Lexing opens at the
/// line rather than at the lead token — a column is an offset from a line start, so
/// a mid-line origin would misplace every column on that line — and the lead token
/// selects where *parsing* begins, which is what lets two declarations on one line
/// each reparse to itself.
///
/// Parsing stays total. A malformed declaration comes back with its error nodes and
/// its diagnostics, exactly as a whole-file parse of the same text reports them; only
/// a coordinate that does not address one declaration is a [`DeclarationRangeRefusal`].
///
/// The heap charge is [`max_parse_bytes`] over the span's length: the token slice,
/// the line table, and the statement-capacity pass all narrow with it, so a caller
/// pricing a reparse prices the declaration rather than the file holding it.
pub fn parse_declaration_at(
    source: &str,
    at: DeclarationRange,
) -> Result<ParsedDeclaration, DeclarationRangeRefusal> {
    let DeclarationRange { span, lead_byte } = at;
    if span.start_byte > span.end_byte
        || span.end_byte > source.len()
        || !source.is_char_boundary(span.start_byte)
        || !source.is_char_boundary(span.end_byte)
        || lead_byte < span.start_byte
        || lead_byte >= span.end_byte
    {
        return Err(DeclarationRangeRefusal::Range);
    }
    // A declaration's own span starts at column 1 of its header line, so the byte
    // before it is a line break when there is one at all. Checking the byte rather
    // than the reported column tests the source instead of trusting the coordinate.
    if span.line == 0 || (span.start_byte != 0 && source.as_bytes()[span.start_byte - 1] != b'\n') {
        return Err(DeclarationRangeRefusal::Origin);
    }
    let mut collector = diagnostic::SyntaxDiagnosticCollector::new();
    let tokens = lexer::lex_range(
        source,
        span.start_byte,
        span.end_byte,
        span.line,
        collector.lexer_sink(),
    );
    // A lead byte no token opens at names no declaration of this source, whatever the
    // text there happens to be: the coordinate is stale rather than the source wrong.
    let lead = tokens
        .iter()
        .position(|token| token.span.start_byte == lead_byte)
        .ok_or(DeclarationRangeRefusal::Origin)?;
    let file = DeclParser::new(source, &tokens[lead..], collector.parser_sink()).parse();
    let [declaration] = Vec::from(file.declarations).try_into().ok().ok_or(
        // Zero declarations means the lead opens no header; more than one means the
        // span runs past this declaration's own end.
        DeclarationRangeRefusal::Shape,
    )?;
    let declaration = match declaration {
        Declaration::Function(function) => BodyDeclaration::Function(function),
        Declaration::Test(test) => BodyDeclaration::Test(test),
        _ => return Err(DeclarationRangeRefusal::Shape),
    };
    Ok(ParsedDeclaration {
        declaration,
        diagnostics: collector.finish(),
    })
}

pub fn parse_expression(source: &str) -> (Option<Expression>, SyntaxDiagnostics) {
    let mut collector = diagnostic::SyntaxDiagnosticCollector::new();
    let tokens = lexer::lex_tokens(source, collector.lexer_sink());
    let gap = tokens
        .first()
        .map_or_else(SourceSpan::default, |token| token.span);
    let expression = {
        let mut sink = collector.parser_sink();
        match parse_expr::ExprParser::new(source, &tokens, gap, &mut sink).parse_complete() {
            parse_expr::ParseComplete::Complete(expr) => Some(expr),
            parse_expr::ParseComplete::Reported => None,
            parse_expr::ParseComplete::Incomplete(span) => {
                sink.push(diagnostic::SyntaxError::new(
                    DiagnosticReason::Parser(ParseDiagnosticReason::Expected(
                        ExpectedSyntax::Expression,
                    )),
                    "expected an expression",
                    None,
                    span,
                ));
                None
            }
        }
    };
    (expression, collector.finish())
}

#[cfg(test)]
mod decl_parser_corpus {
    use super::{
        BinaryOp, Declaration, Diagnostic, Expression, PARSE_SYNTAX, ParsedSource,
        SyntaxDiagnostics, parse_source,
    };

    /// Borrow the complete payload the test expects; these corpus inputs stay
    /// far below the diagnostic ceilings.
    fn complete(diagnostics: &SyntaxDiagnostics) -> &[Diagnostic] {
        diagnostics
            .as_complete()
            .expect("corpus diagnostics stay complete")
            .as_slice()
    }

    /// Parsing is a pure function of the source, so a second parse must yield the
    /// identical AST and diagnostics. Running each corpus input through this also
    /// asserts the parser does not panic on it.
    fn assert_deterministic(source: &str) {
        let first = parse_source(source);
        let second = parse_source(source);
        assert_eq!(
            first.file, second.file,
            "AST is not deterministic for {source:?}"
        );
        assert_eq!(
            first.diagnostics, second.diagnostics,
            "diagnostics are not deterministic for {source:?}"
        );
    }

    #[test]
    fn parses_edge_cases_deterministically() {
        let cases = [
            // module / use
            "module app\n",
            "module shelf::sample\n",
            "module app\nmodule again\n",
            "module 1bad\n",
            "module\n",
            "use std::math\nuse other\n",
            "use 1bad\n",
            "module app\nuse a::b\nconst X: int = 5\n",
            // const, including multi-line and the unparsed/value paths
            "const Max: int = 5\n",
            "const Default = SomeName\n",
            "const Pi2: decimal = std::math::PI\n",
            "const Total: int = 60 * 60\n",
            "const Bad = int\n",
            "const Bad = @nope\n",
            "const Bad: bool = a = b = c\n",
            "const X = some::call(\n  a: 1,\n  b: 2,\n)\n",
            "const X\n",
            "const X: =\n",
            "const X: notatype = 5\n",
            "const 1: int = 5\n",
            // resources, groups, indexes, keyed roots
            "resource Book\n    required title: string\n    tags(pos: int): string\nstore ^books(id: int): Book\n",
            "resource Tag\n    name: string\n",
            "resource Book\n    title: string\n    notes(noteId: string)\n        text: string\nstore ^books: Book\n    index byShelf(shelf, id)\n    index uniq(id) unique\n",
            "resource Book\n    title: string\nstore ^books(): Book\n",
            "resource Book\nstore ^books: Book\n",
            "resource\n    title: string\n",
            "resource Book extra\n    title: string\n",
            "resource Book\n    required missing\nstore ^books: Book\n",
            "resource Book\n    name: string\n        nested: int\nstore ^books: Book\n",
            // functions and parameters
            "pub fn add(a: int, b: int): int\n    return a\n",
            "fn run()\n    return\n",
            "internal fn main()\n    return\n",
            "private fn main()\n    return\n",
            "fn f<T>(x: T)\n    return\n",
            "fn f(x: int = 5)\n    return\n",
            "fn main(value:)\n    return\n",
            "pub fn empty()\n",
            "fn weird(value:)\n    return\n",
            // top-level dispatch errors and stray indentation
            "type Foo = int\n",
            "wat\n",
            "    indented\n",
            // `;;` is the pre-brace doc-comment spelling, which now lexes as an
            // unexpected character. Kept as malformed input: determinism and the
            // no-panic property are what this corpus asserts, and a retired spelling a
            // reader may still type is worth holding both against.
            "module app\n;; a retired doc-comment spelling\nfn main()\n    return\n",
            ";; a retired doc-comment spelling\nresource Tag\n    name: string\n",
            // the current comment spelling, in the same positions
            "module app\n// a comment\nfn main() {\n    return\n}\n",
            "// a leading comment\nresource Tag {\n    name: string\n}\n",
            // statement bodies that exercise StmtParser delegation
            "fn main()\n    foo +\n",
            "fn main()\n    const x: int\n",
            "fn touch(id: int)\n    ^events(id).status = now\n",
            "fn run()\n    log(level: 1, 2)\n",
            "fn classify(n: int)\n    if n < 0\n        return\n    else if n > 0\n        return\n    else\n        return\n",
            // interleaved blank lines and comments inside a resource body
            "resource Book\n    ;; a field\n    required title: string\n\n    required author: string\nstore ^books: Book\n",
            "resource Book {\n    // a field\n    required title: string\n\n    required author: string\n}\nstore ^books: Book\n",
            // trailing blank lines inside a function body before the next decl
            "fn a()\n    return\n\nfn b()\n    return\n",
            "fn a()\n    return\n\n\npub fn b(x: int)\n    return x\n",
            // empty and whitespace-only inputs
            "",
            "\n\n",
            ";; a retired doc-comment spelling alone\n",
            "// a comment alone\n",
        ];
        for source in cases {
            assert_deterministic(source);
        }
    }

    /// `const NAME (: type)? = expr` parses its value by reusing the expression
    /// parser. This pins the value path's AST: a structured expression when the
    /// grammar covers it, and a syntax error with no value when it does not.
    #[test]
    fn const_value_reuses_the_expression_parser() {
        let ParsedSource { file, diagnostics } = parse_source("const Total: int = 60 * 60\n");
        assert!(complete(&diagnostics).is_empty(), "{diagnostics:#?}");
        let Some(Declaration::Const(decl)) = file.declarations.first() else {
            panic!("expected a const declaration: {file:#?}");
        };
        assert_eq!(decl.name, "Total");
        assert_eq!(
            decl.ty.as_ref().map(ToString::to_string).as_deref(),
            Some("int")
        );
        assert!(
            matches!(
                decl.value,
                Some(Expression::Binary {
                    op: BinaryOp::Multiply,
                    ..
                })
            ),
            "expected a multiply expression: {:#?}",
            decl.value
        );

        // A bare type name is not an expression, so it is a syntax error. Total
        // parsing keeps the written value as an error node rather than dropping it.
        let ParsedSource { file, diagnostics } = parse_source("const Bad = int\n");
        assert!(
            complete(&diagnostics)
                .iter()
                .any(|d| d.code == PARSE_SYNTAX),
            "expected a parse error for a type in value position: {diagnostics:#?}"
        );
        let Some(Declaration::Const(decl)) = file.declarations.first() else {
            panic!("expected a const declaration: {file:#?}");
        };
        assert!(
            matches!(decl.value, Some(Expression::Error { .. })),
            "expected an error-node value for `const Bad = int`: {:#?}",
            decl.value
        );
    }

    /// A statement whose value expression is missing — a trailing `=`, statement
    /// keyword, or operator inside a function body — reports the missing operand
    /// at the gap just past the token that introduced it, not the generic
    /// "expected a statement" anchored at the keyword that legitimately starts
    /// the statement.
    #[test]
    fn missing_operand_reports_an_expression_gap_at_the_token() {
        use super::{DiagnosticReason, ExpectedSyntax, ParseDiagnosticReason};

        // Each case names the byte just past the `=`/operator/keyword that the
        // operand should have followed.
        for (source, gap_byte) in [
            (
                "fn f() {\n    const x: int =\n}\n",
                "fn f() {\n    const x: int =".len(),
            ),
            (
                "fn f() {\n    return 1 +\n}\n",
                "fn f() {\n    return 1 +".len(),
            ),
            ("fn f() {\n    delete\n}\n", "fn f() {\n    delete".len()),
            ("fn f() {\n    x =\n}\n", "fn f() {\n    x =".len()),
            (
                "fn f() {\n    if const x = {\n        x\n    }\n}\n",
                "fn f() {\n    if const x =".len(),
            ),
            (
                "fn f() {\n    if {\n        x\n    }\n}\n",
                "fn f() {\n    if".len(),
            ),
            (
                "fn f() {\n    while {\n        x\n    }\n}\n",
                "fn f() {\n    while".len(),
            ),
            (
                "fn f() {\n    match {\n        a => { x }\n    }\n}\n",
                "fn f() {\n    match".len(),
            ),
            (
                "fn f() {\n    if true {\n        x\n    } else if {\n        x\n    }\n}\n",
                "fn f() {\n    if true {\n        x\n    } else if".len(),
            ),
        ] {
            let ParsedSource { diagnostics, .. } = parse_source(source);
            let expression = complete(&diagnostics)
                .iter()
                .find(|d| {
                    d.reason
                        == DiagnosticReason::Parser(ParseDiagnosticReason::Expected(
                            ExpectedSyntax::Expression,
                        ))
                })
                .unwrap_or_else(|| {
                    panic!("expected an expression-gap diagnostic for {source:?}: {diagnostics:#?}")
                });
            assert_eq!(expression.code, PARSE_SYNTAX);
            assert_eq!(
                expression.span.start_byte, gap_byte,
                "gap span should sit just past the introducing token in {source:?}: {diagnostics:#?}"
            );
            assert!(
                expression.message.contains("expected an expression"),
                "{:?}",
                expression.message
            );
            assert!(
                !complete(&diagnostics)
                    .iter()
                    .any(|d| d.message.contains("expected a statement")),
                "the generic statement fallback must be suppressed for {source:?}: {diagnostics:#?}"
            );
        }
    }

    /// An empty `match` scrutinee reports the missing expression exactly once at
    /// the gap past `match`, with no spurious second diagnostic against the first
    /// arm header: the arms still parse cleanly as member paths.
    #[test]
    fn empty_match_scrutinee_reports_one_expression_gap() {
        use super::{DiagnosticReason, ExpectedSyntax, ParseDiagnosticReason};

        let source = "fn f() {\n    match {\n        a => { x }\n    }\n}\n";
        let ParsedSource { diagnostics, .. } = parse_source(source);
        let gaps: Vec<_> = complete(&diagnostics)
            .iter()
            .filter(|d| {
                d.reason
                    == DiagnosticReason::Parser(ParseDiagnosticReason::Expected(
                        ExpectedSyntax::Expression,
                    ))
            })
            .collect();
        assert_eq!(
            gaps.len(),
            1,
            "exactly one expression gap for an empty match scrutinee: {diagnostics:#?}"
        );
        assert!(
            !complete(&diagnostics)
                .iter()
                .any(|d| d.message.contains("match arm is a member path")),
            "the arm `a` must parse cleanly, with no spurious arm diagnostic: {diagnostics:#?}"
        );
    }

    /// An empty assignment target reports the missing expression just before the
    /// `=`, at a valid source position rather than the start of input.
    #[test]
    fn empty_assignment_target_reports_a_gap_before_the_equals() {
        use super::{DiagnosticReason, ExpectedSyntax, ParseDiagnosticReason};

        let source = "fn f() {\n    = 5\n}\n";
        let ParsedSource { diagnostics, .. } = parse_source(source);
        let expression = complete(&diagnostics)
            .iter()
            .find(|d| {
                d.reason
                    == DiagnosticReason::Parser(ParseDiagnosticReason::Expected(
                        ExpectedSyntax::Expression,
                    ))
            })
            .unwrap_or_else(|| panic!("expected an expression-gap diagnostic: {diagnostics:#?}"));
        assert_eq!(expression.span.start_byte, "fn f() {\n    ".len());
        assert!(expression.message.contains("expected an expression"));
    }

    /// A malformed `for` header — an empty iterable or step — reports a single
    /// header diagnostic at a valid position; the inner missing operand is owned
    /// by that header, so it never adds a duplicate expression gap.
    #[test]
    fn empty_for_operand_reports_a_single_header_diagnostic() {
        for source in [
            "fn f() {\n    for x in {\n        x\n    }\n}\n",
            "fn f() {\n    for x in 1..2 by {\n        x\n    }\n}\n",
        ] {
            let ParsedSource { diagnostics, .. } = parse_source(source);
            let header: Vec<_> = complete(&diagnostics)
                .iter()
                .filter(|d| d.message.contains("expected `for <binding> in <iterable>`"))
                .collect();
            assert_eq!(
                header.len(),
                1,
                "exactly one for-header diagnostic for {source:?}: {diagnostics:#?}"
            );
            assert!(
                !complete(&diagnostics)
                    .iter()
                    .any(|d| d.message.contains("expected an expression")),
                "the for header owns recovery; no separate expression gap for {source:?}: {diagnostics:#?}"
            );
        }
    }

    /// An unterminated `(` or a call argument list missing its `,`/`)`, with a
    /// complete operand present, names the missing delimiter at the gap just past
    /// that operand — never the generic "expected a statement" at the keyword, and
    /// never a line-0/column-0 span.
    #[test]
    fn unclosed_delimiter_with_a_complete_operand_names_the_delimiter() {
        // Each case names the missing-delimiter substring and the byte the gap
        // should sit at, just past the complete operand.
        for (source, expected, gap_byte) in [
            (
                "fn f() {\n    return (1\n}\n",
                "expected `)`",
                "fn f() {\n    return (1".len(),
            ),
            (
                "fn f() {\n    return g(1\n}\n",
                "expected `)`",
                "fn f() {\n    return g(1".len(),
            ),
            (
                "fn f() {\n    return g(1 2)\n}\n",
                "expected `,`",
                "fn f() {\n    return g(1".len(),
            ),
        ] {
            let ParsedSource { diagnostics, .. } = parse_source(source);
            let delimiter = complete(&diagnostics)
                .iter()
                .find(|d| d.message.contains(expected))
                .unwrap_or_else(|| {
                    panic!("expected a {expected:?} diagnostic for {source:?}: {diagnostics:#?}")
                });
            assert_eq!(delimiter.code, PARSE_SYNTAX);
            assert_eq!(
                delimiter.span.start_byte, gap_byte,
                "delimiter gap should sit just past the operand in {source:?}: {diagnostics:#?}"
            );
            assert!(
                delimiter.span.line >= 1 && delimiter.span.column >= 1,
                "valid 1-based span for {source:?}: {delimiter:#?}"
            );
            assert!(
                !complete(&diagnostics)
                    .iter()
                    .any(|d| d.message.contains("expected a statement")),
                "the generic statement fallback must be suppressed for {source:?}: {diagnostics:#?}"
            );
        }
    }

    /// A `for` iterable with an unterminated `(` keeps its single header
    /// diagnostic and does not also emit a separate close-delimiter gap: the
    /// header owns recovery for everything inside it.
    #[test]
    fn for_header_unclosed_paren_reports_only_the_header_diagnostic() {
        let source = "fn f() {\n    for x in (1 {\n        x\n    }\n}\n";
        let ParsedSource { diagnostics, .. } = parse_source(source);
        let header: Vec<_> = complete(&diagnostics)
            .iter()
            .filter(|d| d.message.contains("expected `for <binding> in <iterable>`"))
            .collect();
        assert_eq!(
            header.len(),
            1,
            "exactly one for-header diagnostic for {source:?}: {diagnostics:#?}"
        );
        assert!(
            !complete(&diagnostics)
                .iter()
                .any(|d| d.message.contains("expected `)`")),
            "the for header owns recovery; no separate close-delimiter gap for {source:?}: {diagnostics:#?}"
        );
    }

    /// No empty-operand or empty-header statement form may report a diagnostic
    /// at line 0 or column 0 — those are never valid source positions (lines and
    /// columns are 1-based). Every expression-taking statement form is
    /// enumerated: the const/var RHS, return/throw/delete value, assignment RHS
    /// and LHS, the empty `for` header along with its empty iterable and step,
    /// and the `if`/`else if`/`while`/`match` header expressions. The empty
    /// header forms anchor on the consumed keyword span, so an absent operand
    /// never falls back to the line-0/column-0 default.
    #[test]
    fn no_empty_operand_form_reports_a_line_or_column_zero_span() {
        for source in [
            "fn f()\n    const x: int =\n",
            "fn f()\n    var x: int =\n",
            "fn f()\n    return 1 +\n",
            "fn f()\n    throw\n",
            "fn f()\n    delete\n",
            "fn f()\n    x =\n",
            "fn f()\n    = 5\n",
            "fn f()\n    for\n        x\n",
            "fn f()\n    for x in\n        x\n",
            "fn f()\n    for x in 1..2 by\n        x\n",
            "fn f()\n    if\n        x\n",
            "fn f()\n    if const x =\n        x\n",
            "fn f()\n    if true\n        x\n    else if\n        x\n",
            "fn f()\n    while\n        x\n",
            "fn f()\n    match\n        a\n            x\n",
        ] {
            let ParsedSource { diagnostics, .. } = parse_source(source);
            assert!(
                !complete(&diagnostics).is_empty(),
                "expected at least one diagnostic for {source:?}"
            );
            for diagnostic in complete(&diagnostics) {
                assert!(
                    diagnostic.span.line >= 1 && diagnostic.span.column >= 1,
                    "diagnostic at line {} column {} for {source:?}: {diagnostic:#?}",
                    diagnostic.span.line,
                    diagnostic.span.column
                );
            }
        }
    }

    /// A line the parser cannot begin as an expression reports one diagnostic at
    /// the offending token: `*` cannot start an expression, so it reports there.
    #[test]
    fn a_non_statement_line_reports_at_the_failure_token() {
        let ParsedSource { diagnostics, .. } = parse_source("fn f() {\n    * nope\n}\n");
        let diagnostics = complete(&diagnostics);
        assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
        assert!(
            diagnostics[0].message.contains("expected an expression"),
            "{diagnostics:#?}"
        );
        assert_eq!(
            (diagnostics[0].span.line, diagnostics[0].span.column),
            (2, 5),
            "{diagnostics:#?}"
        );
    }
}

#[cfg(test)]
mod nesting_limit {
    use super::{
        Diagnostic, NESTING_DEPTH_LIMIT, NESTING_LIMIT, ParsedSource, SyntaxDiagnostics,
        parse_source,
    };

    /// Borrow the complete payload the test expects; nesting-limit sources
    /// report once per over-deep region, far below the diagnostic ceilings.
    fn complete(diagnostics: &SyntaxDiagnostics) -> &[Diagnostic] {
        diagnostics
            .as_complete()
            .expect("nesting diagnostics stay complete")
            .as_slice()
    }

    /// Parse on a worker thread with the same generous stack the CLI runs the
    /// parser on, so the nesting limit — calibrated for that stack — trips before
    /// the recursion overflows the small default test-thread stack.
    fn parse_on_large_stack(source: String) -> ParsedSource {
        std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || parse_source(&source))
            .expect("spawn parse worker")
            .join()
            .expect("parse worker did not panic")
    }

    fn codes(source: String) -> Vec<&'static str> {
        complete(&parse_on_large_stack(source).diagnostics)
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }

    /// A source with `depth` nested `if` blocks, the deep-statement form. Each
    /// level opens one more brace and holds the next `if`.
    fn nested_ifs(depth: usize) -> String {
        let mut source = String::from("module app\n\npub fn main() {\n");
        for level in 0..depth {
            source.push_str(&format!("if {level} < {} {{\n", level + 1));
        }
        source.push_str("return\n");
        for _ in 0..depth {
            source.push_str("}\n");
        }
        source.push_str("}\n");
        source
    }

    /// A source returning `depth` nested parentheses, the deep-expression form.
    fn nested_parens(depth: usize) -> String {
        let expr = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        format!("module app\n\npub fn main() {{\n    return {expr}\n}}\n")
    }

    /// A flat left-associated `1 op 1 op …` chain of `depth` operators. The AST
    /// nests as deep as the chain is long even though the source is one wide line,
    /// so it must be counted toward the same nesting limit as parentheses.
    fn flat_operator_chain(op: &str, depth: usize) -> String {
        let chain = vec!["1"; depth + 1].join(&format!(" {op} "));
        format!("module app\n\npub fn main() {{\n    return {chain}\n}}\n")
    }

    /// A flat field-access chain `a.f.f.…` of `depth` segments. Each `.f` deepens
    /// the AST by one, so it must be counted like a parenthesis.
    fn field_access_chain(depth: usize) -> String {
        let chain = format!("a{}", ".f".repeat(depth));
        format!("module app\n\npub fn main() {{\n    return {chain}\n}}\n")
    }

    /// `depth` enum members each nested under the previous one as a category via
    /// braces.
    fn nested_enum_members(depth: usize) -> String {
        let mut source = String::from("module app\n\nenum E {\n");
        for level in 0..depth {
            source.push_str(&format!("m{level} {{\n"));
        }
        for _ in 0..depth {
            source.push_str("}\n");
        }
        source.push_str("}\n");
        source
    }

    /// `depth` resource groups each nested under the previous one via braces, with a
    /// leaf field at the bottom so the innermost group has a body.
    fn nested_resource_groups(depth: usize) -> String {
        let mut source = String::from("module app\n\nresource R {\n");
        for level in 0..depth {
            source.push_str(&format!("g{level}(k: int) {{\n"));
        }
        source.push_str("leaf: int\n");
        for _ in 0..depth {
            source.push_str("}\n");
        }
        source.push_str("}\n");
        source
    }

    fn located_nesting_limit(source: String) -> Diagnostic {
        complete(&parse_on_large_stack(source).diagnostics)
            .iter()
            .find(|diagnostic| diagnostic.code == NESTING_LIMIT)
            .expect("a located nesting-limit diagnostic")
            .clone()
    }

    fn nesting_limit_count(source: &str) -> usize {
        complete(&parse_on_large_stack(source.to_string()).diagnostics)
            .iter()
            .filter(|diagnostic| diagnostic.code == NESTING_LIMIT)
            .count()
    }

    /// The recursive-descent parser fails closed at the nesting limit: past it a
    /// deep brace nest skips its body rather than recursing, so the AST (and every
    /// later walk over it) stays bounded no matter how deep the braces go. Without
    /// this bound a deep nest would materialize an AST node and walk frame per
    /// level. A 12.5x-deeper nest must yield essentially the same node count.
    #[test]
    fn over_deep_braces_yield_a_bounded_ast() {
        fn statement_nodes(block: &super::Block) -> usize {
            block
                .statements
                .iter()
                .map(|statement| {
                    1 + match statement {
                        super::Statement::If { then_block, .. } => statement_nodes(then_block),
                        super::Statement::While { body, .. }
                        | super::Statement::For { body, .. }
                        | super::Statement::Transaction { body, .. } => statement_nodes(body),
                        _ => 0,
                    }
                })
                .sum()
        }
        let count = |depth: usize| {
            let parsed = parse_on_large_stack(nested_ifs(depth));
            parsed
                .file
                .function("main")
                .map(|function| statement_nodes(&function.body))
                .unwrap_or(0)
        };
        let shallow = count(NESTING_DEPTH_LIMIT * 4);
        let deep = count(NESTING_DEPTH_LIMIT * 50);
        assert_eq!(
            shallow, deep,
            "a deeper brace nest must not grow the AST with depth \
             (4x-limit={shallow}, 50x-limit={deep})"
        );
    }

    /// A whole over-deep region trips the limit once, not once per brace, so a
    /// deeply nested file yields a single diagnostic rather than a flood.
    #[test]
    fn over_deep_braces_report_the_limit_once() {
        assert_eq!(
            nesting_limit_count(&nested_resource_groups(NESTING_DEPTH_LIMIT * 4)),
            1
        );
        assert_eq!(
            nesting_limit_count(&nested_enum_members(NESTING_DEPTH_LIMIT * 4)),
            1
        );
        assert_eq!(nesting_limit_count(&nested_ifs(NESTING_DEPTH_LIMIT * 4)), 1);
    }

    /// Two independent over-deep enums each report their own overflow: leaving
    /// the first over-deep region re-arms the once-per-region diagnostic.
    #[test]
    fn separate_over_deep_regions_each_report() {
        let nest = |name: &str| {
            let mut source = format!("enum {name} {{\n");
            for level in 0..(NESTING_DEPTH_LIMIT * 2) {
                source.push_str(&format!("m{level} {{\n"));
            }
            for _ in 0..(NESTING_DEPTH_LIMIT * 2) {
                source.push_str("}\n");
            }
            source.push_str("}\n");
            source
        };
        let source = format!("module app\n\n{}\n{}", nest("A"), nest("B"));
        assert_eq!(nesting_limit_count(&source), 2);
    }

    /// Sibling members or statements at the same depth are not nesting; an
    /// arbitrarily wide body must never trip the nesting limit.
    #[test]
    fn wide_bodies_do_not_trip_the_limit() {
        let mut wide_resource = String::from("module app\n\nresource R {\n");
        for index in 0..(NESTING_DEPTH_LIMIT * 10) {
            wide_resource.push_str(&format!("    f{index}: int\n"));
        }
        wide_resource.push_str("}\n");
        assert_eq!(nesting_limit_count(&wide_resource), 0);
    }

    #[test]
    fn deep_flat_operator_chains_report_the_nesting_limit() {
        for op in ["+", "*", "and", "or"] {
            let located = located_nesting_limit(flat_operator_chain(op, NESTING_DEPTH_LIMIT + 50));
            assert!(
                located.span.line > 0,
                "the diagnostic for a deep `{op}` chain is located: {located:?}"
            );
        }
    }

    #[test]
    fn deep_field_access_chains_report_the_nesting_limit() {
        let located = located_nesting_limit(field_access_chain(NESTING_DEPTH_LIMIT + 50));
        assert!(
            located.span.line > 0,
            "the diagnostic for a deep field-access chain is located: {located:?}"
        );
    }

    #[test]
    fn deeply_nested_enum_members_report_the_nesting_limit() {
        let located = located_nesting_limit(nested_enum_members(NESTING_DEPTH_LIMIT + 50));
        assert!(
            located.span.line > 0,
            "the diagnostic for deep enum nesting is located: {located:?}"
        );
    }

    #[test]
    fn deeply_nested_resource_groups_report_the_nesting_limit() {
        let located = located_nesting_limit(nested_resource_groups(NESTING_DEPTH_LIMIT + 50));
        assert!(
            located.span.line > 0,
            "the diagnostic for deep resource-group nesting is located: {located:?}"
        );
    }

    #[test]
    fn deeply_nested_statements_report_the_nesting_limit() {
        let parsed = parse_on_large_stack(nested_ifs(NESTING_DEPTH_LIMIT + 50));
        let located = complete(&parsed.diagnostics)
            .iter()
            .find(|diagnostic| diagnostic.code == NESTING_LIMIT)
            .expect("a nesting-limit diagnostic for deep `if` nesting");
        assert!(
            located.span.line > 0,
            "the diagnostic is located: {located:?}"
        );
    }

    #[test]
    fn deeply_nested_expressions_report_the_nesting_limit() {
        let parsed = parse_on_large_stack(nested_parens(NESTING_DEPTH_LIMIT + 50));
        let located = complete(&parsed.diagnostics)
            .iter()
            .find(|diagnostic| diagnostic.code == NESTING_LIMIT)
            .expect("a nesting-limit diagnostic for deep parens");
        assert!(
            located.span.line > 0,
            "the diagnostic is located: {located:?}"
        );
    }

    #[test]
    fn nesting_just_under_the_limit_parses_clean() {
        assert!(
            !codes(nested_ifs(NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
            "statements just under the limit should parse without the nesting error"
        );
        assert!(
            !codes(nested_parens(NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
            "expressions just under the limit should parse without the nesting error"
        );
        for op in ["+", "*", "and", "or"] {
            assert!(
                !codes(flat_operator_chain(op, NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
                "a `{op}` chain just under the limit should parse without the nesting error"
            );
        }
        assert!(
            !codes(field_access_chain(NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
            "a field-access chain just under the limit should parse without the nesting error"
        );
        assert!(
            !codes(nested_enum_members(NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
            "enum nesting just under the limit should parse without the nesting error"
        );
        assert!(
            !codes(nested_resource_groups(NESTING_DEPTH_LIMIT - 1)).contains(&NESTING_LIMIT),
            "resource-group nesting just under the limit should parse without the nesting error"
        );
    }
}

/// What bounds the statement parser's recursion.
///
/// A brace-delimited nest is refused by the pass that measures it. A trailing clause
/// takes a single inline statement instead of a block, so a nest can recurse through
/// `else`, a `match` arm, an `on more` arm, or a checked arm without opening a brace
/// for that pass to refuse. These pin that the typed depth limit — and not the
/// admitted file length — is what stops every one of those paths.
#[cfg(test)]
mod statement_recursion_depth {
    use super::{
        Block, CheckedBind, Declaration, NESTING_DEPTH_LIMIT, NESTING_LIMIT, ParsedSource,
        Statement, parse_source,
    };

    fn parse_on_large_stack(source: String) -> ParsedSource {
        std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || parse_source(&source))
            .expect("spawn parse worker")
            .join()
            .expect("parse worker did not panic")
    }

    /// The longest chain of nested statement blocks the parse built, which is the depth
    /// the recursive descent reached and the depth every later walk over the tree must
    /// itself recurse to.
    ///
    /// **The enforcement artifact.** The match over `Statement` is exhaustive and names
    /// every field, so a new variant — or a new block on an existing one — fails to
    /// build here rather than quietly adding a recursion path with no bound.
    fn block_depth(block: &Block) -> usize {
        1 + block
            .statements
            .iter()
            .map(statement_depth)
            .max()
            .unwrap_or(0)
    }

    fn deepest(blocks: impl IntoIterator<Item = usize>) -> usize {
        blocks.into_iter().max().unwrap_or(0)
    }

    fn statement_depth(statement: &Statement) -> usize {
        match statement {
            Statement::If {
                condition: _,
                then_block,
                else_ifs,
                else_block,
                span: _,
            } => deepest(
                [block_depth(then_block)]
                    .into_iter()
                    .chain(else_ifs.iter().map(|arm| block_depth(&arm.block)))
                    .chain(else_block.as_ref().map(block_depth)),
            ),
            Statement::IfConst {
                name: _,
                name_span: _,
                ty: _,
                value: _,
                then_block,
                else_ifs,
                else_block,
                span: _,
            }
            | Statement::IfConstChain {
                bindings: _,
                condition: _,
                then_block,
                else_ifs,
                else_block,
                span: _,
            } => deepest(
                [block_depth(then_block)]
                    .into_iter()
                    .chain(else_ifs.iter().map(|arm| block_depth(&arm.block)))
                    .chain(else_block.as_ref().map(block_depth)),
            ),
            Statement::LetElse {
                is_var: _,
                name: _,
                name_span: _,
                ty: _,
                value: _,
                else_block,
                span: _,
            } => block_depth(else_block),
            Statement::While {
                condition: _,
                body,
                span: _,
            }
            | Statement::Transaction { body, span: _ } => block_depth(body),
            Statement::For {
                binding: _,
                order: _,
                iterable: _,
                step: _,
                bound,
                body,
                span: _,
            } => deepest(
                [block_depth(body)].into_iter().chain(
                    bound
                        .as_ref()
                        .and_then(|bound| bound.on_more.as_ref())
                        .map(block_depth),
                ),
            ),
            Statement::Match {
                scrutinee: _,
                arms,
                span: _,
            } => deepest(arms.iter().map(|arm| block_depth(&arm.block))),
            Statement::Checked {
                bind,
                op: _,
                out_of_range,
                zero_divisor,
                span: _,
            } => {
                match bind {
                    CheckedBind::Const {
                        name: _,
                        name_span: _,
                        ty: _,
                    }
                    | CheckedBind::Var {
                        name: _,
                        name_span: _,
                        ty: _,
                    }
                    | CheckedBind::Return => {}
                }
                deepest(
                    out_of_range
                        .as_ref()
                        .map(block_depth)
                        .into_iter()
                        .chain(zero_divisor.as_ref().map(block_depth)),
                )
            }
            Statement::Const {
                name: _,
                name_span: _,
                ty: _,
                value: _,
                span: _,
            }
            | Statement::Var {
                name: _,
                name_span: _,
                keys: _,
                ty: _,
                value: _,
                span: _,
            }
            | Statement::Assign {
                target: _,
                value: _,
                span: _,
            }
            | Statement::CompoundAssign {
                target: _,
                op: _,
                op_span: _,
                value: _,
                span: _,
            }
            | Statement::Delete { path: _, span: _ }
            | Statement::PlaceBinding {
                name: _,
                name_span: _,
                place: _,
                span: _,
            }
            | Statement::Unset { place: _, span: _ }
            | Statement::Return { value: _, span: _ }
            | Statement::Break { span: _ }
            | Statement::Continue { span: _ }
            | Statement::Assert { value: _, span: _ }
            | Statement::Expr { value: _, span: _ }
            | Statement::Require {
                condition: _,
                value: _,
                span: _,
            }
            | Statement::Error { span: _ } => 0,
        }
    }

    /// The deepest tree [`NESTING_DEPTH_LIMIT`] frames of descent can build, counted in
    /// `Block` nodes. Two of them cost no frame: the function body the descent starts
    /// from, and the empty block the refusal stands in place of the clause it declined to
    /// structure. The point of the bound is that it is a constant — the count below must
    /// not move with the length of the file.
    const DEEPEST_BOUNDED_TREE: usize = NESTING_DEPTH_LIMIT + 2;

    /// The deepest statement nest in any function body of `source`.
    fn parsed_depth(source: String) -> (usize, bool) {
        let parsed = parse_on_large_stack(source);
        let reported = parsed
            .diagnostics
            .as_complete()
            .expect("the fixtures stay under the diagnostic ceilings")
            .as_slice()
            .iter()
            .any(|diagnostic| diagnostic.code == NESTING_LIMIT);
        let depth = parsed
            .file
            .declarations
            .iter()
            .map(|declaration| match declaration {
                Declaration::Function(function) => block_depth(&function.body),
                Declaration::Test(test) => block_depth(&test.body),
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        (depth, reported)
    }

    /// A body of `levels` `match` statements, each nested inside the previous one's
    /// single arm. The arm bodies are inline statements, not blocks, so the arm side of
    /// the nest opens no brace of its own.
    fn inline_match_arms(levels: usize) -> String {
        let mut source = String::from("module app\n\nfn main() {\n");
        for _ in 0..levels {
            source.push_str("match a {\nb => ");
        }
        source.push_str("return\n");
        for _ in 0..levels {
            source.push_str("}\n");
        }
        source.push_str("}\n");
        source
    }

    /// A body of `levels` `if` statements, each the inline body of the previous one's
    /// `else`. No brace appears anywhere in the nest.
    fn brace_free_else_chain(levels: usize) -> String {
        let mut source = String::from("module app\n\nfn main() {\n");
        for _ in 0..levels {
            source.push_str("if a\nelse\n");
        }
        source.push_str("return\n}\n");
        source
    }

    /// A body of `levels` bounded `for` loops, each the inline body of the previous
    /// one's `on more` arm. Each loop's own body is an empty braced block, whose descent
    /// closes before the `on more` arm is read.
    fn on_more_chain(levels: usize) -> String {
        let mut source = String::from("module app\n\nfn main() {\n");
        for _ in 0..levels {
            source.push_str("for a in b at most 8 {\n} on more ");
        }
        source.push_str("return\n}\n");
        source
    }

    /// A body of `levels` `checked` operations, each the inline body of the previous
    /// one's `on out_of_range` arm. No brace appears anywhere in the nest.
    fn checked_arm_chain(levels: usize) -> String {
        let mut source = String::from("module app\n\nfn main() {\n");
        for _ in 0..levels {
            source.push_str("const p: int = checked a * b\non out_of_range ");
        }
        source.push_str("return\n}\n");
        source
    }

    /// One clause whose body may be a single inline statement, as a nest that recurses
    /// through that clause alone.
    struct InlineClause {
        label: &'static str,
        /// Frames of [`NESTING_DEPTH_LIMIT`] one level of this shape holds open at once.
        ///
        /// A frame is held only while its descent is on the native stack. An `else`
        /// chain, an `on more` chain, and a `checked` arm chain each hold one open — the
        /// clause's own inline statement. A `for` body's braced descent returns before
        /// its `on more` arm is read, so the loop body costs the chain no held frame. An
        /// inline `match` arm holds two: the `match` body its arms sit in, and the arm's
        /// inline statement.
        frames_per_level: usize,
        /// The deepest nest of this shape the limit admits, as a literal. Asserted
        /// against the derivation from `frames_per_level` below, so neither the limit
        /// nor a shape's frame cost can change without one of the two moving.
        admitted_levels: usize,
        build: fn(usize) -> String,
    }

    /// Every clause whose body may be a single inline statement.
    const INLINE_CLAUSES: [InlineClause; 4] = [
        InlineClause {
            label: "inline match arms",
            frames_per_level: 2,
            admitted_levels: 128,
            build: inline_match_arms,
        },
        InlineClause {
            label: "brace-free else chain",
            frames_per_level: 1,
            admitted_levels: 256,
            build: brace_free_else_chain,
        },
        InlineClause {
            label: "on more chain",
            frames_per_level: 1,
            admitted_levels: 256,
            build: on_more_chain,
        },
        InlineClause {
            label: "checked arm chain",
            frames_per_level: 1,
            admitted_levels: 256,
            build: checked_arm_chain,
        },
    ];

    fn inline_clause_nests(levels: usize) -> Vec<(&'static str, String)> {
        INLINE_CLAUSES
            .iter()
            .map(|clause| (clause.label, (clause.build)(levels)))
            .collect()
    }

    /// The recursion stops at the typed limit on every inline-clause path, and the tree
    /// it hands on is bounded by that limit rather than by how long the file is.
    #[test]
    fn an_inline_clause_nest_stops_at_the_typed_limit() {
        for (label, source) in inline_clause_nests(NESTING_DEPTH_LIMIT * 4) {
            let (depth, reported) = parsed_depth(source);
            assert!(
                depth <= DEEPEST_BOUNDED_TREE,
                "{label} built a tree {depth} blocks deep, past the typed limit of \
                 {NESTING_DEPTH_LIMIT} — the descent on that path is bounded by the \
                 file's length, not by the limit"
            );
            assert!(
                reported,
                "{label} nests past the limit and must refuse with a located \
                 `{NESTING_LIMIT}` finding rather than silently truncating"
            );
        }
    }

    /// The length of the file does not decide the depth. Four lengths, one bound: if the
    /// admitted file length were what kept the recursion off the native stack, this is
    /// where that dependency would show up as a depth that tracks the source.
    #[test]
    fn the_depth_limit_and_not_the_file_length_stops_the_descent() {
        for multiple in [2usize, 4, 8, 16] {
            let levels = NESTING_DEPTH_LIMIT * multiple;
            for (label, source) in inline_clause_nests(levels) {
                let bytes = source.len();
                let (depth, _) = parsed_depth(source);
                assert!(
                    depth <= DEEPEST_BOUNDED_TREE,
                    "{label} at {levels} levels ({bytes} source bytes) built a tree \
                     {depth} blocks deep; the depth follows the file's length"
                );
            }
        }
    }

    /// The limit admits exactly the levels a shape's frames pay for, structures every
    /// one of them, and refuses the next. The boundary is pinned per shape rather than
    /// sampled somewhere below it: a nest at `NESTING_DEPTH_LIMIT / 2` lands on the last
    /// admitted `match` level only because the limit is even and an arm happens to cost
    /// two frames, and it lands nowhere near the boundary of a one-frame shape.
    #[test]
    fn an_inline_clause_nest_is_structured_in_full_up_to_the_level_its_frames_pay_for() {
        for clause in &INLINE_CLAUSES {
            let InlineClause {
                label,
                frames_per_level,
                admitted_levels,
                build,
            } = clause;
            assert_eq!(
                *admitted_levels,
                NESTING_DEPTH_LIMIT / frames_per_level,
                "{label} holds {frames_per_level} frames a level, so a limit of \
                 {NESTING_DEPTH_LIMIT} pays for a level count other than the \
                 {admitted_levels} pinned here"
            );

            let (depth, reported) = parsed_depth(build(*admitted_levels));
            assert!(
                depth >= *admitted_levels,
                "{label} at {admitted_levels} levels built only {depth} blocks, so the \
                 parser refuses nests the limit admits"
            );
            assert!(
                !reported,
                "{label} at {admitted_levels} levels is the last the limit admits and \
                 must not report it"
            );

            let past = admitted_levels + 1;
            let (_, reported) = parsed_depth(build(past));
            assert!(
                reported,
                "{label} at {past} levels is one past what its frames pay for and must \
                 refuse with a located `{NESTING_LIMIT}` finding"
            );
        }
    }
}
