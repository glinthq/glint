; Glint injections for JavaScript, TypeScript and TSX.
; Adapted from tree-sitter-javascript's injections.scm (MIT): tagged template literals such
; as html`...` and css`...` are parsed in the language named by the tag. The string pieces
; of one template are parsed together (injection.combined, per template).
(call_expression
  function: [
    (identifier) @injection.language
    (member_expression
      property: (property_identifier) @injection.language)
  ]
  arguments: (template_string (string_fragment) @injection.content)
  (#set! injection.combined)
  (#set! injection.include-children))
