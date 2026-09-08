/**
 * Tree-sitter grammar for the Lift language.
 *
 * Mirrors src/grammar.lalrpop closely enough for editor highlighting and
 * structural navigation. This is the canonical grammar for non-VS-Code editors
 * (Neovim, Helix, Zed); VS Code highlighting is handled separately (LSP
 * semantic tokens + a TextMate grammar), since VS Code does not consume
 * tree-sitter for classic syntax highlighting.
 *
 * Precedence (lowest to highest): or < and < not < comparison <
 * additive < multiplicative < range < unary < postfix.
 */

const PREC = {
  or: 1,
  and: 2,
  not: 3,
  equality: 4,
  compare: 5,
  union: 6,
  intersection: 7,
  range: 8,
  add: 9,
  mul: 10,
  unary: 11,
  postfix: 12,
};

module.exports = grammar({
  name: 'lift',

  extras: $ => [/\s/, $.line_comment, $.block_comment],

  word: $ => $.identifier,

  rules: {
    // A program is a sequence of `;`-separated expressions.
    source_file: $ => sepBy(';', $._expression),

    // ---- Expressions ------------------------------------------------------
    _expression: $ => choice(
      $.block,
      $.type_definition,
      $.function_definition,
      $.let_expression,
      $.if_expression,
      $.while_expression,
      $.for_expression,
      $.match_expression,
      $.set_expression,
      $.lambda_expression,
      $.assignment,
      $.output_expression,
      $.len_expression,
      $.binary_expression,
      $.unary_expression,
      $.range_expression,
      $._postfix,
    ),

    block: $ => seq('{', sepBy(';', $._expression), '}'),

    // ---- let / var --------------------------------------------------------
    let_expression: $ => seq(
      'let',
      optional('var'),
      field('name', $.identifier),
      optional(seq(':', field('type', $._type))),
      '=',
      field('value', $._expression),
    ),

    // ---- functions --------------------------------------------------------
    function_definition: $ => seq(
      'function',
      choice(
        field('name', $.identifier),
        seq(field('receiver', $.type_reference), '.', field('name', $.identifier)),
      ),
      $.parameter_list,
      ':',
      field('return_type', $._type),
      field('body', $.block),
    ),

    lambda_expression: $ => seq(
      'Lambda',
      $.parameter_list,
      ':',
      field('return_type', $._type),
      field('body', $.block),
    ),

    parameter_list: $ => seq('(', sepBy(',', $.parameter), ')'),

    parameter: $ => seq(
      optional('cpy'),
      field('name', $.identifier),
      ':',
      field('type', $._type),
    ),

    // ---- control flow -----------------------------------------------------
    if_expression: $ => prec.right(seq(
      'if',
      field('condition', $._expression),
      field('consequence', $.block),
      optional($.else_clause),
    )),

    else_clause: $ => seq(
      'else',
      choice($.if_expression, $.block),
    ),

    while_expression: $ => seq(
      'while',
      field('condition', $._expression),
      field('body', $.block),
    ),

    for_expression: $ => seq('for', field('name', $.identifier), 'in', field('source', $._expression), field('body', $.block)),

    match_expression: $ => seq(
      'match',
      field('value', $._expression),
      '{',
      sepBy(',', $.match_arm),
      '}',
    ),
    match_arm: $ => seq(
      field('variant', $.identifier),
      '(',
      sepBy(',', field('binding', $.identifier)),
      ')',
      '=>',
      field('body', $._expression),
    ),
    set_expression: $ => prec(PREC.unary, seq('set', $._expression)),

    // ---- assignment -------------------------------------------------------
    assignment: $ => seq(
      field('target', choice($.identifier, $.field_access)),
      ':=',
      field('value', $._expression),
    ),

    // ---- builtins ---------------------------------------------------------
    output_expression: $ => seq('output', '(', sepBy(',', $._expression), ')'),
    len_expression: $ => seq('len', '(', $._expression, ')'),

    // ---- operators --------------------------------------------------------
    binary_expression: $ => {
      const table = [
        ['or', PREC.or], ['and', PREC.and],
        ['=', PREC.equality], ['<>', PREC.equality],
        ['in', PREC.compare], [seq('not', 'in'), PREC.compare], ['subset', PREC.compare],
        ['union', PREC.union], ['difference', PREC.union], ['intersection', PREC.intersection],
        ['<', PREC.compare], ['>', PREC.compare],
        ['<=', PREC.compare], ['>=', PREC.compare],
        ['+', PREC.add], ['-', PREC.add],
        ['*', PREC.mul], ['/', PREC.mul],
      ];
      return choice(...table.map(([op, p]) => prec.left(p, seq(
        field('left', $._expression),
        field('operator', op),
        field('right', $._expression),
      ))));
    },

    unary_expression: $ => choice(
      prec(PREC.not, seq(field('operator', 'not'), $._expression)),
      prec(PREC.unary, seq(field('operator', '-'), $._expression)),
    ),

    range_expression: $ => prec.left(PREC.range, seq(
      field('start', $._expression),
      '..',
      field('end', $._expression),
    )),

    // ---- postfix: indexing, method calls, field access --------------------
    _postfix: $ => choice(
      $.index_expression,
      $.method_call,
      $.field_access,
      $.call_expression,
      $._atom,
    ),

    index_expression: $ => prec(PREC.postfix, seq(
      field('object', $._postfix),
      '[',
      field('index', $._expression),
      ']',
    )),

    method_call: $ => prec(PREC.postfix + 1, seq(
      field('object', $._postfix),
      '.',
      field('method', $.identifier),
      $.argument_list,
    )),

    field_access: $ => prec(PREC.postfix, seq(
      field('object', $._postfix),
      '.',
      field('field', $.identifier),
    )),

    call_expression: $ => prec(PREC.postfix, seq(
      field('function', $._postfix),
      $.argument_list,
    )),

    argument_list: $ => seq('(', sepBy(',', $.keyword_argument), ')'),
    keyword_argument: $ => seq(field('name', $.identifier), ':', field('value', $._expression)),

    // ---- atoms ------------------------------------------------------------
    _atom: $ => choice(
      $.parenthesized,
      $.list_literal,
      $.map_literal,
      $._literal,
      $.identifier,
    ),

    parenthesized: $ => seq('(', $._expression, ')'),
    list_literal: $ => seq('[', sepBy(',', $._expression), ']'),
    map_literal: $ => seq('#{', sepBy(',', $.map_entry), '}'),
    map_entry: $ => seq(field('key', $._literal), ':', field('value', $._expression)),

    // ---- types ------------------------------------------------------------
    type_definition: $ => seq(
      'type',
      field('name', $.type_reference),
      '=',
      field('definition', $._type_rhs),
    ),

    _type_rhs: $ => choice(
      $._type,
      $.struct_type,
      $.enum_type,
    ),

    struct_type: $ => seq('struct', '(', sepBy(',', $.parameter), ')'),
    enum_type: $ => seq('enum', '(', sepBy(',', $.enum_variant), ')'),
    enum_variant: $ => seq(field('name', $.identifier), '(', sepBy(',', $.parameter), ')'),

    _type: $ => choice(
      $.primitive_type,
      $.list_type,
      $.set_type,
      $.constrained_integer_type,
      $.map_type,
      $.function_type,
      $.type_reference,
    ),

    // Function type labels are part of its call interface.
    function_type: $ => seq(
      'Fn',
      '(',
      sepBy(',', $.function_type_parameter),
      ')',
      ':',
      field('return_type', $._type),
    ),
    function_type_parameter: $ => seq(
      field('name', $.identifier),
      ':',
      field('type', $._type),
    ),

    primitive_type: $ => choice('Int', 'Flt', 'Str', 'Bool', 'Unit', 'Range'),
    list_type: $ => seq('List', 'of', $._type),
    set_type: $ => seq('Set', 'of', $._type),
    constrained_integer_type: $ => prec(1, seq('Int', 'in', '(', $._expression, ')')),
    map_type: $ => seq('Map', 'of', $._type, 'to', $._type),

    // A reference to a user-defined type, e.g. `Person`. Wraps an identifier
    // so highlight queries can colour it as a type. Keyword extraction (via
    // `word: $.identifier`) keeps reserved words like `Map`/`Str`/`of` from
    // being captured here.
    type_reference: $ => $.identifier,

    // ---- literals & tokens ------------------------------------------------
    _literal: $ => choice($.integer, $.float, $.string, $.boolean),

    integer: $ => /-?\d+/,
    float: $ => /-?\d+\.\d+/,
    string: $ => seq("'", repeat(choice(/[^'\\]/, /\\./)), "'"),
    boolean: $ => choice('true', 'false'),

    identifier: $ => /[a-zA-Z_][a-zA-Z0-9_]*/,

    line_comment: $ => token(seq('//', /[^\n\r]*/)),
    block_comment: $ => token(seq('/*', /[^*]*\*+([^/*][^*]*\*+)*/, '/')),
  },
});

function sepBy(sep, rule) {
  return optional(seq(rule, repeat(seq(sep, rule)), optional(sep)));
}
