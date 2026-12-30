; Glint outline for Markdown: headings, nested by section.

(section (atx_heading heading_content: (inline) @name)) @item.heading
; Setext headings do not open a section in tree-sitter-md; they nest under the enclosing
; ATX section.
(setext_heading heading_content: (paragraph) @name) @item.heading
