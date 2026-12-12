//! The inline Markdown file links used by the core contracts.

use std::{fs, io, path::Path};

pub(crate) fn broken_links(root: &Path, source: &Path) -> io::Result<Vec<String>> {
    let root = root.canonicalize()?;
    let text = fs::read_to_string(root.join(source))?;
    let directory = root.join(source.parent().unwrap_or_else(|| Path::new("")));
    let source = source.to_string_lossy().replace('\\', "/");
    let mut missing = Vec::new();

    for (index, line) in text.lines().enumerate() {
        for link in line.split("](").skip(1) {
            let (target, _) = link.split_once(')').ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{source}:{}: missing closing link delimiter", index + 1),
                )
            })?;
            let file = target.split_once('#').map_or(target, |(file, _)| file);
            if file.is_empty() || file.starts_with("https://") || file.starts_with("http://") {
                continue;
            }
            if !directory
                .join(file)
                .canonicalize()
                .is_ok_and(|path| path.starts_with(&root) && path.is_file())
            {
                missing.push(format!("{source}:{}: {target}", index + 1));
            }
        }
    }

    Ok(missing)
}
