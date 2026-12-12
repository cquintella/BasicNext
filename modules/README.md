# Modules

Place project-owned modules beside the entry file or in its `modules/`
directory. An import names a module rather than a filesystem path.
`IMPORT geo.Shapes AS Shapes` looks for `geo/Shapes.bn`, matching directory
and file names letter for letter.

Install separately distributed standard modules in the Basic Next home under
`share/bn/modules/bn` (installed layout) or `modules/bn` (source layout).
Set `BN_HOME` to select that home explicitly. Without it, the toolchain
searches above the entry file, above the working directory, and then relative
to the toolchain executable. Standard modules require an explicit `IMPORT`.

For a native module, install the `.bn` file beside its `.binding` descriptor
and provide its matching native provider. Static compilation uses its
archive. The interpreter and dynamically linked compiled programs use a
shared object in an authorized provider root.

See the [module resolution order](../language/0.7/0.7.md#module-names-and-files-065)
and the [native member contract](../language/0.7/0.7.md#native-members-and-hostnativehandle-070).
