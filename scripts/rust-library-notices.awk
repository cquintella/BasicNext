# The copyright notices of the Rust standard library, from HTML to text, for
# third-party-licenses.sh. A license text that came before is named, not repeated.
function plain(line) {
    gsub(/<[^>]*>/, "", line)
    gsub(/&#60;|&lt;/, "<", line)
    gsub(/&#62;|&gt;/, ">", line)
    gsub(/&#34;|&quot;/, "\"", line)
    gsub(/&#39;/, "'", line)
    gsub(/&amp;|&#38;/, "\\&", line)
    sub(/[ \t]+$/, "", line)
    return line
}
function show(line) {
    if (line == "") {
        blank = 1
        return
    }
    if (blank && shown) print ""
    blank = 0
    shown = 1
    print line
}
/<body>/ { body = 1; next }
!body || /<h2>Table of Contents/ { next }
/<ul>/ { list = 1 }
list { if (/<\/ul>/) list = 0; next }
/<h3/ { package = plain($0); sub(/^[^A-Za-z0-9]*/, "", package); show(""); show("== " package); show(""); next }
/<summary>/ { name = plain($0); sub(/^[ \t]+/, "", name) }
/<pre>/ { inside = 1; text = "" }
inside {
    line = plain($0)
    if (text != "" || line != "") text = text line "\n"
    if (/<\/pre>/) {
        inside = 0
        sub(/^[ \t\n]+/, "", text)
        sub(/\n+$/, "", text)
        if (text in first) show("The same text as " first[text] ".")
        else { first[text] = name " of " package; show(text) }
        show("")
    }
    next
}
{ line = plain($0); sub(/^[ \t]+/, "", line); show(line) }
