# Module and LSP diagnostics
module-not-found = Module could not be loaded from {$path}.
    .title = Module not found
    .code = MODULE_NOT_FOUND
    .label = missing module
    .cause = no module file exists at that path on the module path
    .help = check the IMPORT name and the --module-path directories; the file name must match the module name
binding-invalid = The binding descriptor {$path} cannot be used: {$detail}
    .title = Invalid library binding descriptor
    .code = BINDING_INVALID
    .label = library with an unusable binding descriptor
    .cause = the descriptor shipped beside a standard library module is not a regular file, is too large, or does not follow the descriptor format
    .help = reinstall the standard library; the descriptor is part of the toolchain installation, not of the program
