; Glint injections for tree-sitter-svelte-ng: `<script>` is JavaScript (TypeScript with
; `lang="ts"`), `<style>` CSS unless `lang` names another language, and `{…}` expressions
; and block tags are JavaScript.

((script_element
  (start_tag) @_tag
  (raw_text) @injection.content)
 (#not-match? @_tag "lang\\s*=")
 (#set! injection.language "javascript"))

((style_element
  (start_tag) @_tag
  (raw_text) @injection.content)
 (#not-match? @_tag "lang\\s*=")
 (#set! injection.language "css"))

([
  (script_element
    (start_tag
      (attribute
        (attribute_name) @_attr
        (quoted_attribute_value (attribute_value) @injection.language)))
    (raw_text) @injection.content)
  (style_element
    (start_tag
      (attribute
        (attribute_name) @_attr
        (quoted_attribute_value (attribute_value) @injection.language)))
    (raw_text) @injection.content)
 ]
 (#eq? @_attr "lang"))

((svelte_raw_text) @injection.content
 (#set! injection.language "javascript"))
