; Glint outline for Elixir: modules, protocols, functions and macros.

(call
  target: (identifier) @_keyword
  (arguments (alias) @name)
  (#any-of? @_keyword "defmodule" "defprotocol" "defimpl")) @item.module
(call
  target: (identifier) @_keyword
  (arguments
    [
      (identifier) @name
      (call target: (identifier) @name)
      (binary_operator left: (call target: (identifier) @name))
    ])
  (#any-of? @_keyword "def" "defp" "defdelegate" "defguard" "defguardp")) @item.function
(call
  target: (identifier) @_keyword
  (arguments
    [
      (identifier) @name
      (call target: (identifier) @name)
      (binary_operator left: (call target: (identifier) @name))
    ])
  (#any-of? @_keyword "defmacro" "defmacrop")) @item.macro
