# Bookbuilder

O `bookbuilder.bn` é a ferramenta oficial de processamento, validação e empacotamento da documentação e livro do Basic Next.

Substitui e expande o antigo `book_packages.bn`, incorporando as evoluções recentes da linguagem (Basic Next 0.6.11 a 0.6.14).

## Funcionalidades principais

* **Download direto do GitHub**: Permite obter os fontes mais recentes do repositório oficial (`cquintella/basicnext-book`) através de `HOST.Exec` (com `git clone` e fallback para extração via `curl` + `BNCompress.ZipArchive`).
* **Resolução resiliente de caminhos**: Localiza automaticamente a árvore de capítulos (`docs/book/en`, `../docs/book/en`, etc.) e recursos visuais (`logo.png`) através das novas operações de `HOST.FileSystem`.
* **Criação automática de diretórios**: Garante que o diretório de saída exista antes de gerar os artefatos via `FS.CreateDirectory`.
* **Geração de EPUB 3**: Monta a publicação digital completa contendo metadados, identificador SHA-256 via `BNCrypto`, capa em SVG, navegação estruturada e fallback NCX para leitores EPUB 2.
* **Geração de HTML consolidado**: Produz uma edição de página única (`basic-next-book-en-<versão>.html`) pronta para leitura offline e distribuição web, com folha de estilo unificada e índice interativo.
* **Modo de inspeção e validação (`--check`)**: Verifica a integridade dos capítulos listados em `toc.md` e cataloga os blocos de código Basic Next, distinguindo snippets executáveis de fragmentos ilustrativos.

## Instruções de uso

### Ajuda e opções
```shell
bni run examples/bookbuilder.bn -- --help
```

### Validação dos capítulos e snippets
```shell
bni run examples/bookbuilder.bn -- --check
```

### Construção completa (EPUB 3 e HTML)
```shell
bni run examples/bookbuilder.bn -- --out ./dist
```

### Construção apenas do EPUB 3
```shell
bni run examples/bookbuilder.bn -- --epub --out ./dist
```

### Construção apenas do HTML consolidado
```shell
bni run examples/bookbuilder.bn -- --html --out ./dist
```

### Download dos fontes diretamente do GitHub e construção
```shell
bni run examples/bookbuilder.bn -- --github --out ./dist
```

Também é possível especificar uma URL ou branch/tag customizada do repositório:
```shell
bni run examples/bookbuilder.bn -- --github https://github.com/cquintella/basicnext-book --out ./dist
```

## Compatibilidade retroativa

O utilitário preserva suporte aos argumentos posicionais tradicionais:
```shell
bni run examples/bookbuilder.bn -- [bookDir] [outputDir] [version]
```
Exemplo:
```shell
bni run examples/bookbuilder.bn -- ../docs/book/en ./dist 0.6.14
```
