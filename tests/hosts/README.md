# Host API checks

SPEC.md leaves some behavior to each host: how custom operators and types are registered, and what a schema's
declarations export to after a program changes them. The Python, npm, and Go packages behave the same way there, and
their tests read these files to keep it so. They are not part of the specification; the corpus in
[`../../spec/conformance/`](../../spec/conformance/README.md) is.

- `registration.json`: custom operators, custom types, and functions registered with an engine for one schema. A
  case lists `operators` (each with `symbol` or `keyword`, `kind`, `binding_power`, `associativity`, `input_types`,
  and `return_type`, any of which may be left out to take the host's default), `types` (each with a `name` and a
  `base`), and `functions` (names, each registered with an implementation). It expects the engine to be refused
  with the error code `error`, or to load and then give `parse` the result type `type` or the error code
  `parse_error`.
- `export.json`: a schema is parsed, its declarations are changed by `edits`, and they are exported. A case expects
  the text `export` or the error code `error`. An edit names a `field` by its name, or `Struct.field` for a struct
  field, a `struct`, or a `function`, and sets its `name`, its `type` (type text without a trailing `?`), a
  `constraint` to `value` (JSON, with no number written as an integral float, since TypeScript numbers do not keep
  that difference), or removes a constraint with `remove`; for a function it may set a `param`'s `name` or the
  `result` type.
