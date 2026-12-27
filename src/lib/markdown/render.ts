/**
 * Zero-dependency, XSS-safe Markdown-to-HTML renderer for assistant replies.
 * Escapes all raw HTML first, then renders headings, fenced code blocks, lists, blockquotes,
 * bold, italic, inline code, and http(s) links.
 */

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function renderInline(escaped: string): string {
  // Protect inline code spans first so markers inside backticks are not touched.
  const codeSpans: string[] = [];
  let text = escaped.replace(/`([^`\n]+)`/g, (_, code: string) => {
    const idx = codeSpans.push(`<code>${code}</code>`) - 1;
    return `\u0000CODE${idx}\u0000`;
  });

  // Links: [label](https://...) — only http/https allowed to prevent javascript: XSS.
  text = text.replace(
    /\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g,
    '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>',
  );

  // Bold and italic
  text = text.replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>');
  text = text.replace(/\*([^*\n]+)\*/g, '<em>$1</em>');

  return text.replace(/\u0000CODE(\d+)\u0000/g, (_, idx: string) => codeSpans[Number(idx)] ?? '');
}

const isRow = (line: string) => line.startsWith('|') && line.length > 2;

function row(line: string, cell: 'td' | 'th'): string {
  const cells = line.trim().replace(/^\|/, '').replace(/\|$/, '').split('|');
  return `<tr>${cells.map((text) => `<${cell}>${renderInline(escapeHtml(text.trim()))}</${cell}>`).join('')}</tr>`;
}

export function renderMarkdown(source: string): string {
  const lines = source.replace(/\r\n/g, '\n').split('\n');
  const html: string[] = [];
  let inCode = false;
  let codeLang = '';
  let codeLines: string[] = [];
  let inUl = false;
  let inOl = false;

  const closeLists = () => {
    if (inUl) {
      html.push('</ul>');
      inUl = false;
    }
    if (inOl) {
      html.push('</ol>');
      inOl = false;
    }
  };

  for (let at = 0; at < lines.length; at++) {
    const line = lines[at] ?? '';
    if (line.trimStart().startsWith('```')) {
      if (inCode) {
        const langAttr = codeLang ? ` data-lang="${escapeHtml(codeLang)}"` : '';
        html.push(`<pre${langAttr}><code>${escapeHtml(codeLines.join('\n'))}</code></pre>`);
        inCode = false;
        codeLang = '';
        codeLines = [];
      } else {
        closeLists();
        inCode = true;
        codeLang = line.trimStart().slice(3).trim();
        codeLines = [];
      }
      continue;
    }

    if (inCode) {
      codeLines.push(line);
      continue;
    }

    const trimmed = line.trim();
    if (!trimmed) {
      closeLists();
      continue;
    }

    if (isRow(trimmed) && /^\|?[\s:|-]*-[\s:|-]*$/.test((lines[at + 1] ?? '').trim())) {
      closeLists();
      const body: string[] = [];
      let end = at + 2;
      while (isRow((lines[end] ?? '').trim())) {
        body.push(row(lines[end] ?? '', 'td'));
        end++;
      }
      html.push(
        `<div class="table"><table><thead>${row(trimmed, 'th')}</thead><tbody>${body.join('')}</tbody></table></div>`,
      );
      at = end - 1;
      continue;
    }

    const heading = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (heading) {
      closeLists();
      const level = Math.min(5, (heading[1]?.length ?? 1) + 2); // h3..h5 inside panel
      html.push(`<h${level}>${renderInline(escapeHtml(heading[2] ?? ''))}</h${level}>`);
      continue;
    }

    const ul = /^[-*]\s+(.+)$/.exec(trimmed);
    if (ul) {
      if (inOl) {
        html.push('</ol>');
        inOl = false;
      }
      if (!inUl) {
        html.push('<ul>');
        inUl = true;
      }
      html.push(`<li>${renderInline(escapeHtml(ul[1] ?? ''))}</li>`);
      continue;
    }

    const ol = /^\d+\.\s+(.+)$/.exec(trimmed);
    if (ol) {
      if (inUl) {
        html.push('</ul>');
        inUl = false;
      }
      if (!inOl) {
        html.push('<ol>');
        inOl = true;
      }
      html.push(`<li>${renderInline(escapeHtml(ol[1] ?? ''))}</li>`);
      continue;
    }

    const quote = /^>\s?(.*)$/.exec(trimmed);
    if (quote) {
      closeLists();
      html.push(`<blockquote>${renderInline(escapeHtml(quote[1] ?? ''))}</blockquote>`);
      continue;
    }

    closeLists();
    html.push(`<p>${renderInline(escapeHtml(trimmed))}</p>`);
  }

  if (inCode) {
    const langAttr = codeLang ? ` data-lang="${escapeHtml(codeLang)}"` : '';
    html.push(`<pre${langAttr}><code>${escapeHtml(codeLines.join('\n'))}</code></pre>`);
  }
  closeLists();
  return html.join('');
}
