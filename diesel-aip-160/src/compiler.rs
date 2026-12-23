//! AIP-160 AST validation and compilation into backend predicates.

use super::parser::{self, Argument, Comparable, Comparator, Expression, Value};
use crate::search::{SearchKind, SearchTerm};
use anyhow::{Result, bail, ensure};

/// Scalar comparison delivered to custom field adapters; `:` maps to `Equal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonOperator {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
}

/// Selects who interprets a field's literals and builds its predicates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    /// Schema- or type-driven comparisons, including built-ins and enum wrappers.
    Native,
    /// Application-defined type handled by a field adapter.
    Custom { nullable: bool },
}

/// Built-in portable text transform functions supported by the compiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFunction {
    Lower,
    Upper,
    Length,
}

impl TextFunction {
    /// Filter syntax name of this built-in function.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Lower => "lower",
            Self::Upper => "upper",
            Self::Length => "length",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "lower" => Some(Self::Lower),
            "upper" => Some(Self::Upper),
            "length" => Some(Self::Length),
            _ => None,
        }
    }
}

/// Operations required to compile an AIP-160 expression. Native handlers and
/// comparison adapters receive the original literal spelling and quoting;
/// search adapters receive explicit search terms.
pub trait Aip160FilterCompiler {
    type Predicate;

    fn native_compare(
        &self,
        field: &str,
        operator: Comparator,
        value: &Value,
    ) -> Result<Self::Predicate>;
    fn custom_compare(
        &self,
        field: &str,
        operator: ComparisonOperator,
        value: &Value,
    ) -> Result<Self::Predicate> {
        let _ = (operator, value);
        bail!("custom comparison is not supported for `{field}`")
    }
    fn constant(&self, value: bool) -> Self::Predicate;
    fn and(&self, left: Self::Predicate, right: Self::Predicate) -> Self::Predicate;
    fn or(&self, left: Self::Predicate, right: Self::Predicate) -> Self::Predicate;
    fn not(&self, predicate: Self::Predicate) -> Self::Predicate;
    fn field_type(&self, field: &str) -> Result<FieldType>;
    /// Searchable field names. Include explicitly registered custom search
    /// fields here as well as ordinary text fields. Nontext containment fields
    /// must be omitted unless they deliberately opt into a search adapter.
    fn text_fields(&self) -> &'static [&'static str];
    /// Native text field names eligible for built-in text functions (`lower`,
    /// `upper`, `length`, `starts_with`, `ends_with`, `contains`). Defaults to
    /// `text_fields()`.
    fn native_text_fields(&self) -> &'static [&'static str] {
        self.text_fields()
    }
    /// Compile a standalone predicate function call: `name(args...)`.
    /// Return `Ok(None)` to fall through to built-in functions.
    fn call_function(&self, name: &str, arguments: &[Argument]) -> Result<Option<Self::Predicate>> {
        let _ = (name, arguments);
        Ok(None)
    }
    /// Compile a restriction with a function on the left side: `name(args...) op value`.
    /// Composite right-hand sides are already distributed by the compiler.
    /// Return `Ok(None)` to fall through to built-in functions.
    fn compare_function(
        &self,
        name: &str,
        arguments: &[Argument],
        operator: Comparator,
        value: &Argument,
    ) -> Result<Option<Self::Predicate>> {
        let _ = (name, arguments, operator, value);
        Ok(None)
    }
    /// Compile a restriction with a function on the right side: `field op name(args...)`.
    /// Return `Ok(None)` to fall through to built-in functions.
    fn field_compare_function(
        &self,
        field: &str,
        operator: Comparator,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<Self::Predicate>> {
        let _ = (field, operator, name, arguments);
        Ok(None)
    }
    /// Backend hook for built-in text transform comparisons (`lower`, `upper`,
    /// `length`). Defaults to unsupported.
    fn text_function_compare(
        &self,
        field: &str,
        lhs_function: Option<TextFunction>,
        operator: Comparator,
        value: &Value,
        rhs_function: Option<TextFunction>,
    ) -> Result<Self::Predicate> {
        let _ = (field, operator, value);
        let name = lhs_function
            .or(rhs_function)
            .map_or("unknown", TextFunction::name);
        bail!("unsupported AIP-160 function `{name}`")
    }
    /// Explicit prefix capability. Global expansion requires every searched field
    /// to support prefixes; global overrides must declare their own capability.
    fn supports_prefix(&self, field: Option<&str>) -> bool {
        field.is_none()
            && !self.text_fields().is_empty()
            && self
                .text_fields()
                .iter()
                .all(|f| self.supports_prefix(Some(f)))
    }
    /// Search a registered field using explicit exact, phrase, or prefix semantics.
    /// The default is an escaped, case-insensitive substring match. Compilation
    /// routes `:` here only for registered searchable fields; unquoted `*` and
    /// `null` retain their existing presence/comparison dispatch.
    fn field_search(&self, field: &str, value: &SearchTerm) -> Result<Self::Predicate> {
        ensure!(
            value.kind != SearchKind::Prefix,
            "prefix search is not supported for `{field}`"
        );
        self.ilike(field, substring_pattern(&value.text))
    }

    /// Search a global term. By default, OR together each registered text field's
    /// `field_search`, so field-specific search configuration also applies here.
    fn global_search(&self, value: &SearchTerm) -> Result<Self::Predicate> {
        let mut fields = self.text_fields().iter();
        let first = fields
            .next()
            .ok_or_else(|| anyhow::anyhow!("global search is not supported"))?;
        fields.try_fold(self.field_search(first, value)?, |left, field| {
            Ok(self.or(left, self.field_search(field, value)?))
        })
    }

    /// Match an escaped substring pattern without regard to case, preserving
    /// SQL NULL semantics.
    fn ilike(&self, field: &str, pattern: String) -> Result<Self::Predicate>;
}

/// Parse, validate and compile an AIP-160 filter.
/// Empty filters return None, allowing callers to omit `.filter(...)` entirely.
pub fn compile<C: Aip160FilterCompiler>(
    source: &str,
    compiler: &C,
) -> Result<Option<C::Predicate>> {
    if let Some(result) = fast_compile(source, compiler)? {
        return Ok(result);
    }
    parser::parse_filter(source)?
        .map(|expression| compile_ast(&expression, compiler))
        .transpose()
}

/// A predicate and the independent ranking contributions produced by an operation.
pub struct QueryFilter<P, S> {
    /// Predicate truth is independent of whether the caller selects an ordering.
    pub predicate: P,
    /// Independent contributions; generic composition does not normalize metrics.
    pub signals: Vec<S>,
}

impl<P, S> QueryFilter<P, S> {
    /// Construct a predicate-only result, with no ranking contributions.
    pub fn predicate(predicate: P) -> Self {
        Self {
            predicate,
            signals: Vec::new(),
        }
    }
    fn combine(self, other: Self, combine: impl FnOnce(P, P) -> P) -> Self {
        let mut signals = self.signals;
        signals.extend(other.signals);
        Self {
            predicate: combine(self.predicate, other.predicate),
            signals,
        }
    }
}

/// Opt-in extension of the existing compiler. Default hooks preserve existing
/// predicates and emit no signals. Composition retains positive leaf signals,
/// including leaves in unmatched OR branches. An odd number of NOTs suppresses
/// a signal; double negation restores it. Adapters own metric semantics.
pub trait QueryFilterCompiler: Aip160FilterCompiler {
    /// Application-selected metric representation. Diesel derives use `RankingSignal`.
    type Signal;
    /// Compile one registered field search; defaults to predicate-only behavior.
    fn query_field_search(
        &self,
        field: &str,
        value: &SearchTerm,
    ) -> Result<QueryFilter<Self::Predicate, Self::Signal>> {
        self.field_search(field, value).map(QueryFilter::predicate)
    }
    /// Compile one bare term. The default preserves `global_search` overrides.
    /// Use `query_global_fields` to collect ranked searches from registered fields.
    fn query_global_search(
        &self,
        value: &SearchTerm,
    ) -> Result<QueryFilter<Self::Predicate, Self::Signal>> {
        self.global_search(value).map(QueryFilter::predicate)
    }
    /// Compile a custom comparison after shared presence/NULL validation.
    fn query_custom_compare(
        &self,
        field: &str,
        operator: ComparisonOperator,
        value: &Value,
    ) -> Result<QueryFilter<Self::Predicate, Self::Signal>> {
        self.custom_compare(field, operator, value)
            .map(QueryFilter::predicate)
    }
    /// Compile a standalone predicate function call with optional ranking signals.
    fn query_call_function(
        &self,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<QueryFilter<Self::Predicate, Self::Signal>>> {
        self.call_function(name, arguments)
            .map(|p| p.map(QueryFilter::predicate))
    }
    /// Compile a left-side function restriction with optional ranking signals.
    fn query_compare_function(
        &self,
        name: &str,
        arguments: &[Argument],
        operator: Comparator,
        value: &Argument,
    ) -> Result<Option<QueryFilter<Self::Predicate, Self::Signal>>> {
        self.compare_function(name, arguments, operator, value)
            .map(|p| p.map(QueryFilter::predicate))
    }
    /// Compile a right-side function restriction with optional ranking signals.
    fn query_field_compare_function(
        &self,
        field: &str,
        operator: Comparator,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<QueryFilter<Self::Predicate, Self::Signal>>> {
        self.field_compare_function(field, operator, name, arguments)
            .map(|p| p.map(QueryFilter::predicate))
    }
    /// Apply an operation-specific policy after negative contributions are removed.
    /// The default retains independent signals exactly as returned by the hooks.
    fn finish_signals(&self, signals: Vec<Self::Signal>) -> Result<Vec<Self::Signal>> {
        Ok(signals)
    }
}

/// Expand a global search using the same registered fields as predicate compilation.
pub fn query_global_fields<C: QueryFilterCompiler>(
    compiler: &C,
    value: &SearchTerm,
) -> Result<QueryFilter<C::Predicate, C::Signal>> {
    let mut fields = compiler.text_fields().iter();
    let first = fields
        .next()
        .ok_or_else(|| anyhow::anyhow!("global search is not supported"))?;
    fields.try_fold(compiler.query_field_search(first, value)?, |left, field| {
        let right = compiler.query_field_search(field, value)?;
        Ok(left.combine(right, |a, b| compiler.or(a, b)))
    })
}

/// Parse and validate once through the existing compiler, carrying signals with
/// each predicate. No model registration or second AST walk is needed.
pub fn compile_query<C: QueryFilterCompiler>(
    source: &str,
    compiler: &C,
) -> Result<Option<QueryFilter<C::Predicate, C::Signal>>> {
    if let Some(result) = fast_compile(source, &WithSignals(compiler))? {
        return result
            .map(|result| {
                let signals = result
                    .signals
                    .into_iter()
                    .filter_map(|(positive, signal)| positive.then_some(signal))
                    .collect();
                Ok(QueryFilter {
                    predicate: result.predicate,
                    signals: compiler.finish_signals(signals)?,
                })
            })
            .transpose();
    }
    let expression = parser::parse_filter(source)?;
    expression
        .as_ref()
        .map(|expression| compile_query_ast(expression, compiler))
        .transpose()
}

/// Compile a typed expression, retaining positive ranking signals.
pub fn compile_query_ast<C: QueryFilterCompiler>(
    expression: &Expression,
    compiler: &C,
) -> Result<QueryFilter<C::Predicate, C::Signal>> {
    let result = compile_ast(expression, &WithSignals(compiler))?;
    let signals = result
        .signals
        .into_iter()
        .filter_map(|(positive, signal)| positive.then_some(signal))
        .collect();
    Ok(QueryFilter {
        predicate: result.predicate,
        signals: compiler.finish_signals(signals)?,
    })
}

struct WithSignals<'a, C>(&'a C);
impl<C: QueryFilterCompiler> Aip160FilterCompiler for WithSignals<'_, C> {
    type Predicate = QueryFilter<C::Predicate, (bool, C::Signal)>;
    fn native_compare(&self, f: &str, o: Comparator, v: &Value) -> Result<Self::Predicate> {
        self.0.native_compare(f, o, v).map(QueryFilter::predicate)
    }
    fn custom_compare(&self, f: &str, o: ComparisonOperator, v: &Value) -> Result<Self::Predicate> {
        self.0.query_custom_compare(f, o, v).map(mark_positive)
    }
    fn field_search(&self, f: &str, v: &SearchTerm) -> Result<Self::Predicate> {
        self.0.query_field_search(f, v).map(mark_positive)
    }
    fn global_search(&self, v: &SearchTerm) -> Result<Self::Predicate> {
        self.0.query_global_search(v).map(mark_positive)
    }
    fn constant(&self, v: bool) -> Self::Predicate {
        QueryFilter::predicate(self.0.constant(v))
    }
    fn field_type(&self, f: &str) -> Result<FieldType> {
        self.0.field_type(f)
    }
    fn supports_prefix(&self, field: Option<&str>) -> bool {
        self.0.supports_prefix(field)
    }
    fn text_fields(&self) -> &'static [&'static str] {
        self.0.text_fields()
    }
    fn native_text_fields(&self) -> &'static [&'static str] {
        self.0.native_text_fields()
    }
    fn call_function(&self, name: &str, arguments: &[Argument]) -> Result<Option<Self::Predicate>> {
        self.0
            .query_call_function(name, arguments)
            .map(|p| p.map(mark_positive))
    }
    fn compare_function(
        &self,
        name: &str,
        arguments: &[Argument],
        operator: Comparator,
        value: &Argument,
    ) -> Result<Option<Self::Predicate>> {
        self.0
            .query_compare_function(name, arguments, operator, value)
            .map(|p| p.map(mark_positive))
    }
    fn field_compare_function(
        &self,
        field: &str,
        operator: Comparator,
        name: &str,
        arguments: &[Argument],
    ) -> Result<Option<Self::Predicate>> {
        self.0
            .query_field_compare_function(field, operator, name, arguments)
            .map(|p| p.map(mark_positive))
    }
    fn text_function_compare(
        &self,
        field: &str,
        lhs_function: Option<TextFunction>,
        operator: Comparator,
        value: &Value,
        rhs_function: Option<TextFunction>,
    ) -> Result<Self::Predicate> {
        self.0
            .text_function_compare(field, lhs_function, operator, value, rhs_function)
            .map(QueryFilter::predicate)
    }
    fn ilike(&self, f: &str, p: String) -> Result<Self::Predicate> {
        self.0.ilike(f, p).map(QueryFilter::predicate)
    }
    fn and(&self, a: Self::Predicate, b: Self::Predicate) -> Self::Predicate {
        a.combine(b, |left, right| self.0.and(left, right))
    }
    fn or(&self, a: Self::Predicate, b: Self::Predicate) -> Self::Predicate {
        a.combine(b, |left, right| self.0.or(left, right))
    }
    fn not(&self, mut a: Self::Predicate) -> Self::Predicate {
        a.predicate = self.0.not(a.predicate);
        for (positive, _) in &mut a.signals {
            *positive = !*positive;
        }
        a
    }
}
fn mark_positive<P, S>(q: QueryFilter<P, S>) -> QueryFilter<P, (bool, S)> {
    QueryFilter {
        predicate: q.predicate,
        signals: q.signals.into_iter().map(|s| (true, s)).collect(),
    }
}

/// Compile an expression built by the parser or typed search helpers.
/// Callers constructing arbitrary trees must keep them within parser limits.
pub fn compile_ast<C: Aip160FilterCompiler>(
    expression: &Expression,
    compiler: &C,
) -> Result<C::Predicate> {
    compile_expression(expression, compiler, None)
}

fn search<C: Aip160FilterCompiler>(
    compiler: &C,
    field: Option<&str>,
    term: &SearchTerm,
) -> Result<C::Predicate> {
    if let Some(field) = field {
        compiler.field_type(field)?;
        ensure!(
            compiler.text_fields().contains(&field),
            "field `{field}` is not searchable"
        );
    }
    if term.kind == SearchKind::Prefix {
        SearchTerm::prefix(&term.text)?;
        ensure!(
            compiler.supports_prefix(field),
            "prefix search is not supported for {}",
            field.unwrap_or("global search (all configured fields must support prefixes)")
        );
    }
    match field {
        Some(field) => compiler.field_search(field, term),
        None => compiler.global_search(term),
    }
}

enum RestrictionTarget<'a> {
    Field {
        field: &'a str,
        operator: Comparator,
    },
    Function {
        name: &'a str,
        arguments: &'a [Argument],
        operator: Comparator,
    },
}

fn compile_expression<C: Aip160FilterCompiler>(
    expression: &Expression,
    compiler: &C,
    restriction: Option<&RestrictionTarget<'_>>,
) -> Result<C::Predicate> {
    match expression {
        Expression::Search { field, term } => {
            ensure!(
                restriction.is_none(),
                "typed searches cannot inherit a restriction"
            );
            search(compiler, field.as_deref(), term)
        }
        Expression::And(expressions) | Expression::Or(expressions) => {
            let mut expressions = expressions.iter();
            let first = expressions
                .next()
                .ok_or_else(|| anyhow::anyhow!("empty Boolean group"))?;
            expressions.try_fold(
                compile_expression(first, compiler, restriction)?,
                |left, right| {
                    let right = compile_expression(right, compiler, restriction)?;
                    Ok(if matches!(expression, Expression::And(_)) {
                        compiler.and(left, right)
                    } else {
                        compiler.or(left, right)
                    })
                },
            )
        }
        Expression::Not(expression) => {
            Ok(compiler.not(compile_expression(expression, compiler, restriction)?))
        }
        Expression::Restriction {
            left,
            operator,
            right,
        } => {
            ensure!(
                restriction.is_none(),
                "a comparison's right side accepts only literals and logical operators"
            );
            match left {
                Comparable::Member(_) => {
                    let field = field_name(left)?;
                    // Validate even for composite arguments, so unknown fields fail consistently.
                    compiler.field_type(&field)?;
                    match right {
                        Argument::Comparable(Comparable::Function { name, arguments }) => {
                            dispatch_field_compare_function(
                                compiler, &field, *operator, name, arguments,
                            )
                        }
                        Argument::Comparable(value) => {
                            compare(compiler, &field, *operator, &literal(value)?)
                        }
                        Argument::Composite(expression) => {
                            let target = RestrictionTarget::Field {
                                field: &field,
                                operator: *operator,
                            };
                            compile_expression(expression, compiler, Some(&target))
                        }
                    }
                }
                Comparable::Function { name, arguments } => match right {
                    Argument::Comparable(_) => {
                        dispatch_compare_function(compiler, name, arguments, *operator, right)
                    }
                    Argument::Composite(expression) => {
                        let target = RestrictionTarget::Function {
                            name,
                            arguments,
                            operator: *operator,
                        };
                        compile_expression(expression, compiler, Some(&target))
                    }
                },
            }
        }
        Expression::Global(comparable) => match comparable {
            Comparable::Function { name, arguments } => match restriction {
                Some(RestrictionTarget::Field { field, operator }) => {
                    dispatch_field_compare_function(compiler, field, *operator, name, arguments)
                }
                Some(RestrictionTarget::Function {
                    name: lhs_name,
                    arguments: lhs_args,
                    operator,
                }) => {
                    let right = Argument::Comparable(comparable.clone());
                    dispatch_compare_function(compiler, lhs_name, lhs_args, *operator, &right)
                }
                None => dispatch_call_function(compiler, name, arguments),
            },
            Comparable::Member(_) => {
                let value = literal(comparable)?;
                match restriction {
                    Some(RestrictionTarget::Field { field, operator }) => {
                        compare(compiler, field, *operator, &value)
                    }
                    Some(RestrictionTarget::Function {
                        name,
                        arguments,
                        operator,
                    }) => {
                        let right = Argument::Comparable(comparable.clone());
                        dispatch_compare_function(compiler, name, arguments, *operator, &right)
                    }
                    None => {
                        // Bare true, false and null remain search terms.
                        search(compiler, None, &SearchTerm::from_literal(&value)?)
                    }
                }
            }
        },
    }
}

fn dispatch_call_function<C: Aip160FilterCompiler>(
    compiler: &C,
    name: &str,
    arguments: &[Argument],
) -> Result<C::Predicate> {
    if let Some(predicate) = compiler.call_function(name, arguments)? {
        return Ok(predicate);
    }
    if let Some(predicate) = builtin_call(compiler, name, arguments)? {
        return Ok(predicate);
    }
    bail!("unsupported AIP-160 function `{name}`")
}

fn dispatch_compare_function<C: Aip160FilterCompiler>(
    compiler: &C,
    name: &str,
    arguments: &[Argument],
    operator: Comparator,
    value: &Argument,
) -> Result<C::Predicate> {
    if let Some(predicate) = compiler.compare_function(name, arguments, operator, value)? {
        return Ok(predicate);
    }
    if let Some(predicate) = builtin_compare_function(compiler, name, arguments, operator, value)? {
        return Ok(predicate);
    }
    bail!("unsupported AIP-160 function `{name}`")
}

fn dispatch_field_compare_function<C: Aip160FilterCompiler>(
    compiler: &C,
    field: &str,
    operator: Comparator,
    name: &str,
    arguments: &[Argument],
) -> Result<C::Predicate> {
    if let Some(predicate) = compiler.field_compare_function(field, operator, name, arguments)? {
        return Ok(predicate);
    }
    if let Some(predicate) =
        builtin_field_compare_function(compiler, field, operator, name, arguments)?
    {
        return Ok(predicate);
    }
    bail!("unsupported AIP-160 function `{name}`")
}

fn require_native_text_arg<C: Aip160FilterCompiler>(
    compiler: &C,
    fn_name: &str,
    argument: &Argument,
) -> Result<String> {
    let Argument::Comparable(comparable) = argument else {
        bail!("`{fn_name}()` requires a field name argument");
    };
    let field = field_name(comparable)?;
    compiler.field_type(&field)?;
    ensure!(
        compiler.native_text_fields().contains(&field.as_str()),
        "`{fn_name}()` requires a native text field; `{field}` is not a native text field"
    );
    Ok(field)
}

fn require_literal_arg(fn_name: &str, argument: &Argument) -> Result<Value> {
    let Argument::Comparable(comparable) = argument else {
        bail!("`{fn_name}()` requires a literal argument");
    };
    literal(comparable)
}

fn builtin_call<C: Aip160FilterCompiler>(
    compiler: &C,
    name: &str,
    arguments: &[Argument],
) -> Result<Option<C::Predicate>> {
    let kind = match name {
        "starts_with" => 0,
        "ends_with" => 1,
        "contains" => 2,
        _ => return Ok(None),
    };
    ensure!(
        arguments.len() == 2,
        "`{name}()` expects exactly 2 arguments (field, literal)"
    );
    let field = require_native_text_arg(compiler, name, &arguments[0])?;
    let value = require_literal_arg(name, &arguments[1])?;
    let pattern = match kind {
        0 => prefix_pattern(&value.text),
        1 => suffix_pattern(&value.text),
        _ => substring_pattern(&value.text),
    };
    compiler.ilike(&field, pattern).map(Some)
}

fn builtin_compare_function<C: Aip160FilterCompiler>(
    compiler: &C,
    name: &str,
    arguments: &[Argument],
    operator: Comparator,
    value: &Argument,
) -> Result<Option<C::Predicate>> {
    let Some(lhs_fn) = TextFunction::from_name(name) else {
        return Ok(None);
    };
    ensure!(
        arguments.len() == 1,
        "`{name}()` expects exactly 1 argument (field)"
    );
    let field = require_native_text_arg(compiler, name, &arguments[0])?;
    let (rhs_val, rhs_fn) = match value {
        Argument::Comparable(Comparable::Member(_)) => (require_literal_arg(name, value)?, None),
        Argument::Comparable(Comparable::Function {
            name: rname,
            arguments: rargs,
        }) => {
            let Some(rhs_fn) = TextFunction::from_name(rname)
                .filter(|f| matches!(f, TextFunction::Lower | TextFunction::Upper))
            else {
                bail!("unsupported AIP-160 function `{rname}`");
            };
            ensure!(
                lhs_fn != TextFunction::Length,
                "length() comparison accepts only integer literals"
            );
            ensure!(
                rargs.len() == 1,
                "`{rname}()` expects exactly 1 argument (literal)"
            );
            (require_literal_arg(rname, &rargs[0])?, Some(rhs_fn))
        }
        Argument::Composite(_) => bail!("unexpected composite argument"),
    };
    compiler
        .text_function_compare(&field, Some(lhs_fn), operator, &rhs_val, rhs_fn)
        .map(Some)
}

fn builtin_field_compare_function<C: Aip160FilterCompiler>(
    compiler: &C,
    field: &str,
    operator: Comparator,
    name: &str,
    arguments: &[Argument],
) -> Result<Option<C::Predicate>> {
    let Some(rhs_fn) = TextFunction::from_name(name)
        .filter(|f| matches!(f, TextFunction::Lower | TextFunction::Upper))
    else {
        return Ok(None);
    };
    ensure!(
        compiler.native_text_fields().contains(&field),
        "`{name}()` comparison requires a native text field; `{field}` is not a native text field"
    );
    ensure!(
        arguments.len() == 1,
        "`{name}()` expects exactly 1 argument (literal)"
    );
    let rhs_val = require_literal_arg(name, &arguments[0])?;
    compiler
        .text_function_compare(field, None, operator, &rhs_val, Some(rhs_fn))
        .map(Some)
}

// Single-pass zero-AST compiler for the common case:
// flat AND/OR/NOT/parenthesized comparisons with unescaped single-segment tokens.
// Returns Ok(None) to fall back to the full parser whenever it encounters
// dots, escapes, function calls, or anything unexpected.
fn fast_compile<C: Aip160FilterCompiler>(
    source: &str,
    compiler: &C,
) -> Result<Option<Option<C::Predicate>>> {
    if source.len() > parser::MAX_FILTER_BYTES {
        return Ok(None);
    }
    let bytes = source.as_bytes();
    let mut cursor = FastCursor {
        source,
        bytes,
        pos: 0,
        tokens: 0,
    };
    cursor.skip_ws();
    if cursor.pos == bytes.len() {
        return Ok(Some(None));
    }
    let Some(expr) = cursor.expression(compiler, 0) else {
        return Ok(None);
    };
    cursor.skip_ws();
    if cursor.pos != bytes.len() {
        return Ok(None);
    }
    Ok(Some(Some(expr)))
}

struct FastCursor<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: usize,
}

#[derive(Clone, Copy)]
struct FastToken<'a> {
    text: &'a str,
    quoted: bool,
    start: usize,
    end: usize,
}

impl<'a> FastCursor<'a> {
    #[inline]
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    #[inline]
    fn bump_token(&mut self) -> bool {
        self.tokens += 1;
        self.tokens <= parser::MAX_TOKENS
    }

    #[inline]
    fn peek_byte(&self) -> Option<u8> {
        let mut p = self.pos;
        while p < self.bytes.len() && self.bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        self.bytes.get(p).copied()
    }

    #[inline]
    fn next_value(&mut self) -> Option<FastToken<'a>> {
        let ws_start = self.pos;
        self.skip_ws();
        let start = self.pos;
        let &b = self.bytes.get(start)?;
        if b < 0x20 || b == 0x7f || !self.bump_token() {
            return None;
        }
        let _ = ws_start;
        if b == b'"' || b == b'\'' {
            let quote = b;
            let mut p = start + 1;
            while p < self.bytes.len() {
                let c = self.bytes[p];
                if c == quote {
                    let text = &self.source[start + 1..p];
                    self.pos = p + 1;
                    return Some(FastToken {
                        text,
                        quoted: true,
                        start,
                        end: self.pos,
                    });
                }
                if c == b'\\' || c < 0x20 || c == 0x7f {
                    return None;
                }
                p += 1;
            }
            None
        } else {
            if matches!(
                b,
                b'(' | b')'
                    | b'.'
                    | b','
                    | b':'
                    | b'='
                    | b'<'
                    | b'>'
                    | b'!'
                    | b'&'
                    | b'|'
                    | b'['
                    | b']'
                    | b'\\'
            ) {
                return None;
            }
            let mut p = start;
            while p < self.bytes.len() {
                let c = self.bytes[p];
                if c >= 0x80 || c <= 0x20 || c == 0x7f {
                    if c >= 0x80 {
                        return None;
                    }
                    break;
                }
                if matches!(
                    c,
                    b'(' | b')'
                        | b'.'
                        | b','
                        | b':'
                        | b'='
                        | b'<'
                        | b'>'
                        | b'!'
                        | b'"'
                        | b'\''
                        | b'&'
                        | b'|'
                        | b'['
                        | b']'
                        | b'\\'
                ) {
                    break;
                }
                p += 1;
            }
            self.pos = p;
            Some(FastToken {
                text: &self.source[start..p],
                quoted: false,
                start,
                end: p,
            })
        }
    }

    #[inline]
    fn next_comparator(&mut self) -> Option<Comparator> {
        let saved = self.pos;
        self.skip_ws();
        let &b = self.bytes.get(self.pos)?;
        let op = match b {
            b':' => {
                self.pos += 1;
                Comparator::Has
            }
            b'=' => {
                if self.bytes.get(self.pos + 1) == Some(&b'=') {
                    self.pos = saved;
                    return None;
                }
                self.pos += 1;
                Comparator::Equal
            }
            b'<' => {
                if self.bytes.get(self.pos + 1) == Some(&b'=') {
                    self.pos += 2;
                    Comparator::LessThanOrEqual
                } else {
                    self.pos += 1;
                    Comparator::LessThan
                }
            }
            b'>' => {
                if self.bytes.get(self.pos + 1) == Some(&b'=') {
                    self.pos += 2;
                    Comparator::GreaterThanOrEqual
                } else {
                    self.pos += 1;
                    Comparator::GreaterThan
                }
            }
            b'!' if self.bytes.get(self.pos + 1) == Some(&b'=') => {
                self.pos += 2;
                Comparator::NotEqual
            }
            _ => {
                self.pos = saved;
                return None;
            }
        };
        if !self.bump_token() {
            self.pos = saved;
            return None;
        }
        Some(op)
    }

    #[inline]
    fn consume_char(&mut self, ch: u8) -> bool {
        let saved = self.pos;
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&ch) && self.bump_token() {
            self.pos += 1;
            true
        } else {
            self.pos = saved;
            false
        }
    }

    #[inline]
    fn peek_keyword(&mut self, kw: &str) -> bool {
        let saved = self.pos;
        let saved_tokens = self.tokens;
        let Some(tok) = self.next_value() else {
            self.pos = saved;
            self.tokens = saved_tokens;
            return false;
        };
        if !tok.quoted
            && tok.text == kw
            && tok.start > saved
            && self
                .bytes
                .get(self.pos)
                .is_some_and(|b| b.is_ascii_whitespace())
        {
            true
        } else {
            self.pos = saved;
            self.tokens = saved_tokens;
            false
        }
    }

    fn expression<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        depth: usize,
    ) -> Option<C::Predicate> {
        if depth > parser::MAX_NESTING {
            return None;
        }
        let mut left = self.factor(compiler, depth)?;
        loop {
            let saved = self.pos;
            let saved_tokens = self.tokens;
            if self.peek_keyword("AND") {
                let right = self.factor(compiler, depth)?;
                left = compiler.and(left, right);
                continue;
            }
            let Some(next) = self.peek_byte() else {
                break;
            };
            if next == b')' {
                break;
            }
            // Implicit AND requires whitespace separation.
            self.skip_ws();
            if self.pos == saved {
                self.tokens = saved_tokens;
                return None;
            }
            let right = self.factor(compiler, depth)?;
            left = compiler.and(left, right);
        }
        Some(left)
    }

    fn factor<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        depth: usize,
    ) -> Option<C::Predicate> {
        let mut left = self.term(compiler, depth)?;
        while self.peek_keyword("OR") {
            let right = self.term(compiler, depth)?;
            left = compiler.or(left, right);
        }
        Some(left)
    }

    fn term<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        depth: usize,
    ) -> Option<C::Predicate> {
        let saved = self.pos;
        let saved_tokens = self.tokens;
        let negate = if let Some(tok) = self.next_value() {
            if !tok.quoted && tok.text == "NOT" {
                if !self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| b.is_ascii_whitespace())
                {
                    return None;
                }
                true
            } else {
                self.pos = saved;
                self.tokens = saved_tokens;
                self.consume_char(b'-')
            }
        } else {
            self.pos = saved;
            self.tokens = saved_tokens;
            self.consume_char(b'-')
        };

        let pred = if self.consume_char(b'(') {
            let inner = self.expression(compiler, depth + 1)?;
            if !self.consume_char(b')') {
                return None;
            }
            inner
        } else {
            let first = self.next_value()?;
            if !first.quoted && matches!(first.text, "AND" | "OR" | "NOT") {
                return None;
            }
            // Any dot or function call falls back to the full parser.
            if self
                .bytes
                .get(self.pos)
                .is_some_and(|&b| b == b'.' || b == b'(')
            {
                return None;
            }
            let _ = first.end;
            if let Some(op) = self.next_comparator() {
                if first.quoted || !parser::valid_name(first.text) {
                    return None;
                }
                if compiler.field_type(first.text).is_err() {
                    return None;
                }
                if self.consume_char(b'(') {
                    let inner = self.composite_for_field(compiler, first.text, op, depth + 1)?;
                    if !self.consume_char(b')') {
                        return None;
                    }
                    inner
                } else {
                    let val_tok = self.next_value()?;
                    if !val_tok.quoted && matches!(val_tok.text, "AND" | "OR" | "NOT") {
                        return None;
                    }
                    if self
                        .bytes
                        .get(self.pos)
                        .is_some_and(|&b| b == b'.' || b == b'(')
                    {
                        return None;
                    }
                    let val = Value {
                        text: val_tok.text.to_owned(),
                        quoted: val_tok.quoted,
                    };
                    compare(compiler, first.text, op, &val).ok()?
                }
            } else {
                let val = Value {
                    text: first.text.to_owned(),
                    quoted: first.quoted,
                };
                let term = SearchTerm::from_literal(&val).ok()?;
                search(compiler, None, &term).ok()?
            }
        };
        Some(if negate { compiler.not(pred) } else { pred })
    }

    fn composite_for_field<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        field: &str,
        op: Comparator,
        depth: usize,
    ) -> Option<C::Predicate> {
        if depth > parser::MAX_NESTING {
            return None;
        }
        let mut left = self.composite_factor(compiler, field, op, depth)?;
        loop {
            let saved = self.pos;
            let saved_tokens = self.tokens;
            if self.peek_keyword("AND") {
                let right = self.composite_factor(compiler, field, op, depth)?;
                left = compiler.and(left, right);
                continue;
            }
            let next = self.peek_byte()?;
            if next == b')' {
                break;
            }
            self.skip_ws();
            if self.pos == saved {
                self.tokens = saved_tokens;
                return None;
            }
            let right = self.composite_factor(compiler, field, op, depth)?;
            left = compiler.and(left, right);
        }
        Some(left)
    }

    fn composite_factor<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        field: &str,
        op: Comparator,
        depth: usize,
    ) -> Option<C::Predicate> {
        let mut left = self.composite_term(compiler, field, op, depth)?;
        while self.peek_keyword("OR") {
            let right = self.composite_term(compiler, field, op, depth)?;
            left = compiler.or(left, right);
        }
        Some(left)
    }

    fn composite_term<C: Aip160FilterCompiler>(
        &mut self,
        compiler: &C,
        field: &str,
        op: Comparator,
        depth: usize,
    ) -> Option<C::Predicate> {
        let saved = self.pos;
        let saved_tokens = self.tokens;
        let negate = if let Some(tok) = self.next_value() {
            if !tok.quoted && tok.text == "NOT" {
                if !self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|b| b.is_ascii_whitespace())
                {
                    return None;
                }
                true
            } else {
                self.pos = saved;
                self.tokens = saved_tokens;
                self.consume_char(b'-')
            }
        } else {
            self.pos = saved;
            self.tokens = saved_tokens;
            self.consume_char(b'-')
        };
        let pred = if self.consume_char(b'(') {
            let inner = self.composite_for_field(compiler, field, op, depth + 1)?;
            if !self.consume_char(b')') {
                return None;
            }
            inner
        } else {
            let val_tok = self.next_value()?;
            if !val_tok.quoted && matches!(val_tok.text, "AND" | "OR" | "NOT") {
                return None;
            }
            if self
                .bytes
                .get(self.pos)
                .is_some_and(|&b| b == b'.' || b == b'(')
            {
                return None;
            }
            let val = Value {
                text: val_tok.text.to_owned(),
                quoted: val_tok.quoted,
            };
            compare(compiler, field, op, &val).ok()?
        };
        Some(if negate { compiler.not(pred) } else { pred })
    }
}

fn field_name(comparable: &Comparable) -> Result<String> {
    match comparable {
        Comparable::Member(parts) => {
            ensure!(
                parts
                    .first()
                    .is_some_and(|part| !part.quoted && parser::valid_name(&part.text))
                    && parts
                        .iter()
                        .skip(1)
                        .all(|part| !part.quoted && !part.text.is_empty()),
                "left side must be a resource field name"
            );
            Ok(parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join("."))
        }
        Comparable::Function { name, .. } => bail!("unsupported AIP-160 function `{name}`"),
    }
}

fn literal(comparable: &Comparable) -> Result<Value> {
    match comparable {
        Comparable::Member(parts) => {
            // Dotted text on the right is a literal (e.g. 1.5 or example.com),
            // never a field-to-field comparison.
            ensure!(
                parts.len() == 1 || parts.iter().all(|part| !part.quoted),
                "a literal cannot traverse a quoted value"
            );
            if parts.len() == 1 {
                return Ok(parts[0].clone());
            }
            Ok(Value {
                text: parts
                    .iter()
                    .map(|part| part.text.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
                quoted: parts[0].quoted,
            })
        }
        Comparable::Function { name, .. } => bail!("unsupported AIP-160 function `{name}`"),
    }
}

fn compare<C: Aip160FilterCompiler>(
    compiler: &C,
    field: &str,
    operator: Comparator,
    value: &Value,
) -> Result<C::Predicate> {
    // Presence and NULL validation stay on the comparison path. Nontext
    // containment never enters the search hooks.
    if operator == Comparator::Has
        && (value.quoted || (value.text != "*" && value.text != "null"))
        && compiler.text_fields().contains(&field)
    {
        return search(compiler, Some(field), &SearchTerm::from_literal(value)?);
    }
    match compiler.field_type(field)? {
        FieldType::Native => compiler.native_compare(field, operator, value),
        FieldType::Custom { nullable } => {
            if operator == Comparator::Has && !value.quoted && value.text == "*" {
                return if nullable {
                    compiler.custom_compare(
                        field,
                        ComparisonOperator::NotEqual,
                        &Value {
                            text: "null".into(),
                            quoted: false,
                        },
                    )
                } else {
                    Ok(compiler.constant(true))
                };
            }
            if !value.quoted && value.text == "null" {
                ensure!(nullable, "field `{field}` is not nullable");
                ensure!(
                    matches!(operator, Comparator::Equal | Comparator::NotEqual),
                    "null supports only = and != comparisons"
                );
            }
            compiler.custom_compare(field, comparison_operator(operator), value)
        }
    }
}

fn comparison_operator(operator: Comparator) -> ComparisonOperator {
    match operator {
        Comparator::Equal | Comparator::Has => ComparisonOperator::Equal,
        Comparator::NotEqual => ComparisonOperator::NotEqual,
        Comparator::LessThan => ComparisonOperator::LessThan,
        Comparator::LessThanOrEqual => ComparisonOperator::LessThanOrEqual,
        Comparator::GreaterThan => ComparisonOperator::GreaterThan,
        Comparator::GreaterThanOrEqual => ComparisonOperator::GreaterThanOrEqual,
    }
}

#[doc(hidden)]
pub fn search_pattern(value: &str) -> String {
    substring_pattern(value)
}

fn escape_like(value: &str, leading_wildcard: bool, trailing_wildcard: bool) -> String {
    let mut out = String::with_capacity(
        value.len() + usize::from(leading_wildcard) + usize::from(trailing_wildcard) + 2,
    );
    if leading_wildcard {
        out.push('%');
    }
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    if trailing_wildcard {
        out.push('%');
    }
    out
}

pub(crate) fn substring_pattern(value: &str) -> String {
    escape_like(value, true, true)
}

pub(crate) fn prefix_pattern(value: &str) -> String {
    escape_like(value, false, true)
}

pub(crate) fn suffix_pattern(value: &str) -> String {
    escape_like(value, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum Predicate {
        Native(String, Comparator, Value),
        Custom(String, ComparisonOperator, Value),
        Search(String, String),
        SearchValue(String, SearchTerm),
        Constant(bool),
        And(Box<Self>, Box<Self>),
        Or(Box<Self>, Box<Self>),
        Not(Box<Self>),
    }

    struct TestCompiler(&'static [&'static str]);

    impl Aip160FilterCompiler for TestCompiler {
        type Predicate = Predicate;

        fn native_compare(&self, field: &str, op: Comparator, value: &Value) -> Result<Predicate> {
            Ok(Predicate::Native(field.into(), op, value.clone()))
        }
        fn custom_compare(
            &self,
            field: &str,
            op: ComparisonOperator,
            value: &Value,
        ) -> Result<Predicate> {
            Ok(Predicate::Custom(field.into(), op, value.clone()))
        }
        fn constant(&self, value: bool) -> Predicate {
            Predicate::Constant(value)
        }
        fn and(&self, left: Predicate, right: Predicate) -> Predicate {
            Predicate::And(Box::new(left), Box::new(right))
        }
        fn or(&self, left: Predicate, right: Predicate) -> Predicate {
            Predicate::Or(Box::new(left), Box::new(right))
        }
        fn not(&self, predicate: Predicate) -> Predicate {
            Predicate::Not(Box::new(predicate))
        }
        fn field_type(&self, field: &str) -> Result<FieldType> {
            match field {
                "name" | "age" | "payload.details" => Ok(FieldType::Native),
                "code" => Ok(FieldType::Custom { nullable: false }),
                "optional" => Ok(FieldType::Custom { nullable: true }),
                _ => bail!("unknown test field `{field}`"),
            }
        }
        fn text_fields(&self) -> &'static [&'static str] {
            self.0
        }
        fn ilike(&self, field: &str, pattern: String) -> Result<Predicate> {
            Ok(Predicate::Search(field.into(), pattern))
        }
    }

    fn compiled(source: &str) -> Predicate {
        compile(source, &TestCompiler(&["name"])).unwrap().unwrap()
    }

    fn value(text: &str, quoted: bool) -> Value {
        Value {
            text: text.into(),
            quoted,
        }
    }
    fn native(field: &str, op: Comparator, text: &str, quoted: bool) -> Predicate {
        Predicate::Native(field.into(), op, value(text, quoted))
    }
    fn custom(field: &str, op: ComparisonOperator, text: &str, quoted: bool) -> Predicate {
        Predicate::Custom(field.into(), op, value(text, quoted))
    }

    #[test]
    fn native_handlers_receive_original_literals_and_all_operators() {
        for (token, op) in [
            ("=", Comparator::Equal),
            ("!=", Comparator::NotEqual),
            ("<", Comparator::LessThan),
            ("<=", Comparator::LessThanOrEqual),
            (">", Comparator::GreaterThan),
            (">=", Comparator::GreaterThanOrEqual),
            (":", Comparator::Has),
        ] {
            for (literal, text, quoted) in [
                ("001", "001", false),
                ("'001'", "001", true),
                ("null", "null", false),
                ("'*'", "*", true),
                ("a.b", "a.b", false),
            ] {
                assert_eq!(
                    compiled(&format!("age{token}{literal}")),
                    native("age", op, text, quoted)
                );
            }
        }
        assert_eq!(
            compiled("payload.details:*"),
            native("payload.details", Comparator::Has, "*", false)
        );
    }

    #[test]
    fn adapters_receive_literals_without_wildcard_or_numeric_conversion() {
        for (source, text, quoted) in [
            ("code=001", "001", false),
            ("code='001'", "001", true),
            ("code='a*b'", "a*b", true),
            ("code='null'", "null", true),
            ("code:'*'", "*", true),
        ] {
            assert_eq!(
                compiled(source),
                custom("code", ComparisonOperator::Equal, text, quoted)
            );
        }
        assert_eq!(
            compiled("code>=100"),
            custom("code", ComparisonOperator::GreaterThanOrEqual, "100", false)
        );
    }

    #[test]
    fn custom_null_and_presence_respect_nullability_and_quoting() {
        assert_eq!(
            compiled("optional=null"),
            custom("optional", ComparisonOperator::Equal, "null", false)
        );
        for source in ["optional!=null", "optional:*"] {
            assert_eq!(
                compiled(source),
                custom("optional", ComparisonOperator::NotEqual, "null", false)
            );
        }
        assert_eq!(compiled("code:*"), Predicate::Constant(true));
        assert_eq!(
            compiled("optional='null'"),
            custom("optional", ComparisonOperator::Equal, "null", true)
        );
        for source in ["code=null", "optional>null", "optional:null", "missing:*"] {
            assert!(compile(source, &TestCompiler(&[])).is_err(), "{source}");
        }
    }

    #[test]
    fn composite_arguments_and_mixed_fields_preserve_boolean_structure() {
        assert_eq!(
            compiled("age>=(001 OR NOT '002') AND code=3"),
            Predicate::And(
                Box::new(Predicate::Or(
                    Box::new(native("age", Comparator::GreaterThanOrEqual, "001", false)),
                    Box::new(Predicate::Not(Box::new(native(
                        "age",
                        Comparator::GreaterThanOrEqual,
                        "002",
                        true
                    ))))
                )),
                Box::new(custom("code", ComparisonOperator::Equal, "3", false))
            )
        );
        assert_eq!(
            compiled("name=A AND code=B OR code=C"),
            Predicate::And(
                Box::new(native("name", Comparator::Equal, "A", false)),
                Box::new(Predicate::Or(
                    Box::new(custom("code", ComparisonOperator::Equal, "B", false)),
                    Box::new(custom("code", ComparisonOperator::Equal, "C", false))
                ))
            )
        );
    }

    #[test]
    fn global_search_escapes_patterns_and_uses_only_declared_text_fields() {
        for literal in ["true", "null", "001", "a.b"] {
            assert_eq!(
                compiled(literal),
                Predicate::Search("name".into(), format!("%{literal}%"))
            );
        }
        assert_eq!(
            compiled(r"'50%_off\\path'"),
            Predicate::Search("name".into(), r"%50\%\_off\\path%".into())
        );
        assert!(compile("search", &TestCompiler(&[])).is_err());
        assert_eq!(
            compile("search", &TestCompiler(&["name", "other"])).unwrap(),
            Some(Predicate::Or(
                Box::new(Predicate::Search("name".into(), "%search%".into())),
                Box::new(Predicate::Search("other".into(), "%search%".into()))
            ))
        );
    }

    struct SearchCompiler {
        global_override: bool,
    }

    impl Aip160FilterCompiler for SearchCompiler {
        type Predicate = Predicate;
        fn native_compare(&self, field: &str, op: Comparator, value: &Value) -> Result<Predicate> {
            TestCompiler(&[]).native_compare(field, op, value)
        }
        fn field_type(&self, field: &str) -> Result<FieldType> {
            TestCompiler(&[]).field_type(field)
        }
        fn text_fields(&self) -> &'static [&'static str] {
            &["name", "optional"]
        }
        fn ilike(&self, field: &str, pattern: String) -> Result<Predicate> {
            TestCompiler(&[]).ilike(field, pattern)
        }
        fn field_search(&self, field: &str, value: &SearchTerm) -> Result<Predicate> {
            // Record the raw value instead of converting it to a LIKE pattern.
            Ok(Predicate::SearchValue(field.into(), value.clone()))
        }
        fn global_search(&self, value: &SearchTerm) -> Result<Predicate> {
            if self.global_override {
                return self.field_search("document", value);
            }
            // Exercise the actual trait default through a wrapper without an override.
            compile_default_global(self, value)
        }
        fn constant(&self, value: bool) -> Predicate {
            TestCompiler(&[]).constant(value)
        }
        fn and(&self, a: Predicate, b: Predicate) -> Predicate {
            TestCompiler(&[]).and(a, b)
        }
        fn or(&self, a: Predicate, b: Predicate) -> Predicate {
            TestCompiler(&[]).or(a, b)
        }
        fn not(&self, a: Predicate) -> Predicate {
            TestCompiler(&[]).not(a)
        }
    }

    fn compile_default_global(compiler: &SearchCompiler, value: &SearchTerm) -> Result<Predicate> {
        struct DefaultGlobal<'a>(&'a SearchCompiler);
        impl Aip160FilterCompiler for DefaultGlobal<'_> {
            type Predicate = Predicate;
            fn native_compare(&self, f: &str, o: Comparator, v: &Value) -> Result<Predicate> {
                self.0.native_compare(f, o, v)
            }
            fn field_type(&self, f: &str) -> Result<FieldType> {
                self.0.field_type(f)
            }
            fn text_fields(&self) -> &'static [&'static str] {
                self.0.text_fields()
            }
            fn ilike(&self, f: &str, p: String) -> Result<Predicate> {
                self.0.ilike(f, p)
            }
            fn field_search(&self, f: &str, v: &SearchTerm) -> Result<Predicate> {
                self.0.field_search(f, v)
            }
            fn constant(&self, v: bool) -> Predicate {
                self.0.constant(v)
            }
            fn and(&self, a: Predicate, b: Predicate) -> Predicate {
                self.0.and(a, b)
            }
            fn or(&self, a: Predicate, b: Predicate) -> Predicate {
                self.0.or(a, b)
            }
            fn not(&self, a: Predicate) -> Predicate {
                self.0.not(a)
            }
        }
        DefaultGlobal(compiler).global_search(value)
    }

    fn searched(field: &str, text: &str, quoted: bool) -> Predicate {
        Predicate::SearchValue(
            field.into(),
            SearchTerm::from_literal(&value(text, quoted)).unwrap(),
        )
    }

    #[test]
    fn search_hooks_preserve_values_override_global_and_compose() {
        let compiler = SearchCompiler {
            global_override: true,
        };
        let run = |s| compile(s, &compiler).unwrap().unwrap();
        for (source, text, quoted) in [
            ("name:001", "001", false),
            ("name:'diesel engine'", "diesel engine", true),
            ("name:'50%_*'", "50%_*", true),
            ("name:'null'", "null", true),
            ("name:'*'", "*", true),
        ] {
            assert_eq!(run(source), searched("name", text, quoted));
        }
        assert_eq!(
            run("'diesel engine'"),
            searched("document", "diesel engine", true)
        );
        assert_eq!(
            run("name:diesel engine"),
            Predicate::And(
                Box::new(searched("name", "diesel", false)),
                Box::new(searched("document", "engine", false))
            )
        );
        assert_eq!(
            run("NOT name:(diesel OR 'engine room') AND age>=001"),
            Predicate::And(
                Box::new(Predicate::Not(Box::new(Predicate::Or(
                    Box::new(searched("name", "diesel", false)),
                    Box::new(searched("name", "engine room", true))
                )))),
                Box::new(native("age", Comparator::GreaterThanOrEqual, "001", false))
            )
        );
        let compiler = SearchCompiler {
            global_override: false,
        };
        assert_eq!(
            compile("'diesel engine'", &compiler).unwrap(),
            Some(Predicate::Or(
                Box::new(searched("name", "diesel engine", true)),
                Box::new(searched("optional", "diesel engine", true))
            ))
        );
        // Presence, NULL and nontext containment bypass field search.
        for source in ["name:*", "name:null", "name='a*'", "payload.details:diesel"] {
            assert_eq!(run(source), compiled(source));
        }
    }

    #[test]
    fn query_compilation_dispatches_each_operation_once_and_keeps_boolean_truth() {
        use std::cell::Cell;
        struct Counting(Cell<usize>);
        impl Aip160FilterCompiler for Counting {
            type Predicate = Predicate;
            fn native_compare(&self, f: &str, o: Comparator, v: &Value) -> Result<Predicate> {
                self.0.set(self.0.get() + 1);
                TestCompiler(&[]).native_compare(f, o, v)
            }
            fn field_type(&self, f: &str) -> Result<FieldType> {
                TestCompiler(&[]).field_type(f)
            }
            fn text_fields(&self) -> &'static [&'static str] {
                &["name"]
            }
            fn ilike(&self, _: &str, _: String) -> Result<Predicate> {
                panic!("ranked operation must not compile its predicate a second time")
            }
            fn constant(&self, v: bool) -> Predicate {
                TestCompiler(&[]).constant(v)
            }
            fn and(&self, a: Predicate, b: Predicate) -> Predicate {
                TestCompiler(&[]).and(a, b)
            }
            fn or(&self, a: Predicate, b: Predicate) -> Predicate {
                TestCompiler(&[]).or(a, b)
            }
            fn not(&self, a: Predicate) -> Predicate {
                TestCompiler(&[]).not(a)
            }
        }
        impl QueryFilterCompiler for Counting {
            type Signal = String;
            fn query_field_search(
                &self,
                f: &str,
                v: &SearchTerm,
            ) -> Result<QueryFilter<Predicate, String>> {
                self.0.set(self.0.get() + 1);
                Ok(QueryFilter {
                    predicate: TestCompiler(&[]).field_search(f, v)?,
                    signals: vec![v.text.clone()],
                })
            }
            fn query_global_search(
                &self,
                v: &SearchTerm,
            ) -> Result<QueryFilter<Predicate, String>> {
                query_global_fields(self, v)
            }
        }
        let source = "name:(diesel OR NOT engine) AND age>=3 AND NOT (NOT manual)";
        let compiler = Counting(Cell::new(0));
        let result = compile_query(source, &compiler).unwrap().unwrap();
        assert_eq!(compiler.0.get(), 4);
        assert_eq!(result.signals, ["diesel", "manual"]);
        assert_eq!(result.predicate, compiled(source));
        assert!(compile_query("name=(age=3)", &compiler).is_err());
        assert!(compile_query("", &compiler).unwrap().is_none());
    }

    #[test]
    fn invalid_fields_and_nested_restrictions_fail_before_dispatch() {
        for source in [
            "unknown=A",
            "unknown=(A OR B)",
            "'name'=A",
            "42=name",
            "name=(code=A)",
            "name=helper()",
            "regex(name, 'a')",
            "name='a'.b",
            "name == 'A'",
        ] {
            assert!(compile(source, &TestCompiler(&[])).is_err(), "{source}");
        }
        for source in ["", " \n "] {
            assert_eq!(compile(source, &TestCompiler(&[])).unwrap(), None);
        }
    }
}
