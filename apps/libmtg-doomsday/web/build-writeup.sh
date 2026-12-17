#!/bin/sh
# Render a writeup's markdown source to its deployable HTML.
#   web/build-writeup.sh web/turbo-tamiyo.md web/writeup-turbo-tamiyo-10-13-26.html
# Markdown conventions: YAML `title:` front matter; `> **Takeaway:** …` renders as the callout
# box; `::: howto` / `::: vocab` / `::: hands` fenced divs pick up their styles; a table column
# aligned `---:` is numeric (gold), `:---:` is a dim numeric column.
set -e
exec pandoc "$1" --from markdown+pipe_tables+fenced_divs+raw_html --to html5 \
  --template "$(dirname "$0")/writeup.template.html" --wrap=none -o "$2"
