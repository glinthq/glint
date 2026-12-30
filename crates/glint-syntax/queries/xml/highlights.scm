; Glint supplements for tree-sitter-xml (last-match precedence: placed after the bundled
; query). Tags look like HTML's: bracket delimiters, attribute names as attributes, whole
; quoted values as strings, entity references as escapes.

(Attribute (Name) @attribute)
(AttValue) @string
(AttValue ["\"" "'"] @string)
(PseudoAtt (Name) @attribute)
(PseudoAttValue) @string
(PseudoAttValue ["\"" "'"] @string)
[(EntityRef) (CharRef) (PEReference)] @string.escape
(STag ["<" ">"] @punctuation.bracket)
(ETag ["</" ">"] @punctuation.bracket)
(EmptyElemTag ["<" "/>"] @punctuation.bracket)
