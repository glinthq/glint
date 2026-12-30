; Glint injections for Vue single-file components, parsed with tree-sitter-html.
; `<script>` is JavaScript and `<style>` CSS unless a `lang` attribute names another
; language (`lang="ts"`, `lang="scss"`); directive values (`v-if="…"`, `:prop="…"`,
; `@click="…"`, `#slot="…"`) are JavaScript expressions.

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

((attribute
  (attribute_name) @_attr
  (quoted_attribute_value (attribute_value) @injection.content))
 (#match? @_attr "^(v-|:|@|#)")
 (#set! injection.language "javascript"))
