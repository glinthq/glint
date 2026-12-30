; Glint outline for YAML: mapping keys, nested. Keys holding mappings are modules, the
; others fields.

(block_mapping_pair key: (_) @name value: (block_node (block_mapping))) @item.module
(block_mapping_pair key: (_) @name value: (flow_node (flow_mapping))) @item.module
(block_mapping_pair key: (_) @name) @item.field
(flow_pair key: (_) @name value: (flow_node (flow_mapping))) @item.module
(flow_pair key: (_) @name) @item.field
