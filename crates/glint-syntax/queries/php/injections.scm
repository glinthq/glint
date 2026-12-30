; Glint injections for tree-sitter-php: the text around `<?php … ?>` is HTML, parsed as one
; document (as in tree-sitter-php's injections-text.scm, which the crate does not export).
; `"document"` is Glint's value: all the text of the file, not the pieces under one parent,
; so `<p><?= $a ?></p>` is one element.

((text) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined "document"))
