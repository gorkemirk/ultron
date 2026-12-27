import { describe, expect, it } from 'vitest';
import { renderMarkdown } from './render';

describe('renderMarkdown', () => {
  it('escapes raw HTML and rejects javascript links', () => {
    const out = renderMarkdown('<script>alert(1)</script> [bad](javascript:alert(1))');
    expect(out).not.toContain('<script>');
    expect(out).not.toContain('href="javascript:');
  });

  it('renders headings, lists, code blocks, inline formatting, and https links', () => {
    const out = renderMarkdown(
      '# Başlık\n\nMerhaba **dünya** ve `kod` [TCMB](https://tcmb.gov.tr)\n\n- bir\n- iki\n\n```ts\nconst x = 1 < 2;\n```',
    );
    expect(out).toContain('<h3>Başlık</h3>');
    expect(out).toContain('<strong>dünya</strong>');
    expect(out).toContain('<code>kod</code>');
    expect(out).toContain('href="https://tcmb.gov.tr"');
    expect(out).toContain('<ul><li>bir</li><li>iki</li></ul>');
    expect(out).toContain('<pre data-lang="ts"><code>const x = 1 &lt; 2;</code></pre>');
  });

  it('draws tables', () => {
    const html = renderMarkdown('| A | B |\n|---|:-:|\n| **1** | <b> |\n\nEnd');
    expect(html).toContain('<th>A</th><th>B</th>');
    expect(html).toContain('<td><strong>1</strong></td><td>&lt;b&gt;</td>');
    expect(html).toContain('<p>End</p>');
  });
});
