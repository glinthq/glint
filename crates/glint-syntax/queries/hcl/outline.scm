; Glint outline for HCL and Terraform: blocks (`resource "aws_s3_bucket" "logs"`) and
; attributes.

(block (identifier) @context (string_lit)+ @name) @item.module
(block (identifier) @name) @item.module
(attribute (identifier) @name) @item.field
