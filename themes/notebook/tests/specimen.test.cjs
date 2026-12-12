const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {buildSpecimen} = require('./specimen.cjs');

test('code and worked-example presentation stays in component files', () => {
  for (const name of ['study']) {
    const css = fs.readFileSync(path.join(__dirname, `../shared/styles/layouts/${name}.css`), 'utf8')
      // A layout may space ordinary figures while excluding code figures.
      .replaceAll('figure:not(.code-listing)', 'figure');
    assert.doesNotMatch(css, /\.(?:code-|json-explorer|medal-flow|flow-|notebook-traversal|traversal-|notebook-result|result-|notebook-comparison|comparison-|notebook-diagram|diagram-|notebook-observation|observation-|study-observation)/);
  }
});

test('entry presentation belongs to its component, not the overview layout', () => {
  const css = fs.readFileSync(path.join(__dirname, '../shared/styles/entries/notebook.css'), 'utf8');
  assert.match(css, /@import "\.\.\/components\/entry\.css"/);
  assert.doesNotMatch(css, /\.(?:journal-entry|journal-excerpt|journal-date)/);
});

test('stress specimens publish long and untagged entries through the real pipeline', () => {
  const project = buildSpecimen('stress');
  try {
    const read = name => fs.readFileSync(path.join(project.output, name), 'utf8');
    assert.equal(JSON.parse(read('search/index.json')).documents.length, 7);
    const article = read('notes/long-title.html');
    assert.ok(article.includes('reader enlarges the text'));
    assert.equal([...article.matchAll(/class="paper-tag"/g)].length, 20);
    assert.match(article, /<table>/);
    const untagged = read('notes/untagged.html');
    assert.doesNotMatch(untagged, /class="study-topics"/);
    const code = read('notes/component-specimens.html');
    const contents = code.match(/<div class="toc">([\s\S]*?)<\/ul>/)[1];
    const destinations = [...contents.matchAll(/href="#([^"]+)"/g)].map(match => match[1]);
    const sections = [...code.matchAll(/<h2><a\b[^>]*\bid="([^"]+)"[^>]*>[\s\S]*?<\/h2>/g)].map(match => match[1]);
    assert.equal(sections.length, 9);
    assert.deepEqual(destinations, sections, 'The contents list exposes every specimen section');
    const authoring = path.join(__dirname, '../example/authoring');
    for (const name of fs.readdirSync(authoring).filter(name => name.endsWith('.org'))) {
      assert.ok(code.includes(`href="../examples/org/${name}" download`));
      assert.deepEqual(fs.readFileSync(path.join(project.output, 'examples/org', name)), fs.readFileSync(path.join(authoring, name)), 'Downloads contain the actual authoring source');
    }
    assert.match(code, /id="specimen-line-2"/);
    assert.match(code, /class="code-note"/);
    assert.match(code, /class="code-caption"/);
    assert.equal([...code.matchAll(/class="notebook-observation"/g)].length, 2);
    assert.match(code, /role="note" aria-label="Zero is still a value"/);
    assert.match(code, /id="code-snippet--observation-example-L2"/);
    assert.match(code, /href="#code-snippet--observation-example-L2"/);
    const source = fs.readFileSync(path.join(__dirname, '../example/authoring/traversal.org'), 'utf8');
    const figure = source.match(/<figure[\s\S]*?<\/figure>/)[0];
    assert.ok(code.includes(figure), 'The Org authoring example and published specimen must agree');
    assert.equal([...code.matchAll(/class="notebook-traversal"/g)].length, 2);
    for (const line of [2, 3]) assert.ok(code.includes(`id="code-snippet--traversal-example-L${line}"`));
    assert.doesNotMatch(code, /rust-exhibits/);
    const results = fs.readFileSync(path.join(__dirname, '../example/authoring/results.org'), 'utf8');
    for (const [figure] of results.matchAll(/<figure[\s\S]*?<\/figure>/g)) {
      assert.ok(code.includes(figure), 'Authored result figures survive the real website build');
    }
    const comparison = fs.readFileSync(path.join(__dirname, '../example/authoring/comparison.org'), 'utf8');
    const pair = comparison.match(/<figure[\s\S]*?<\/figure>/)[0];
    assert.ok(code.includes(pair), 'The Org comparison and published specimen must agree');
    const values = [...pair.matchAll(/<pre[^>]*><code>([\s\S]*?)<\/code><\/pre>/g)].map(match=>JSON.parse(match[1]));
    assert.equal(values.length,2);
    assert.deepEqual(values[0],values[1], 'The whitespace comparison must not change the data');
    assert.match(code,/class="notebook-diagram"/);
    assert.match(code,/alt="Line plot connecting the synthetic points/);
    for (const name of ['notebook-plot.svg', 'sample-plot.svg']) {
      assert.deepEqual(fs.readFileSync(path.join(project.output,'static/diagrams',name)),
        fs.readFileSync(path.join(__dirname,'../example/static/diagrams',name)));
    }
    assert.equal([...read('feed.html').matchAll(/class="publication-resource publication-resource--article"/g)].length, 2);
    const home = read('index.html');
    const entries = html => [...html.matchAll(/<article class="[^"]*\bjournal-entry\b[^"]*"[^>]*>([\s\S]*?)<\/article>/g)].map(match => match[1]);
    const details = entry => ({
      title: entry.match(/<h[234]>([\s\S]*?)<\/h[234]>/)[1],
      date: entry.match(/<time datetime="([^"]+)">([^<]+)<\/time>/).slice(1),
    });
    assert.match(read('notes.html'), /journal-entry--illustrated/);
    assert.equal(entries(home).length, 5);
    assert.deepEqual(entries(home).map(details), entries(read('notes.html')).map(details));
    for (const page of ['notes.html', 'tags/design.html', 'notes/component-specimens.html']) {
      assert.doesNotMatch(read(page), /journal-entry--featured/);
    }
  } finally {project.dispose();}
});

test('empty specimens publish useful collection pages without invented entries', () => {
  const project = buildSpecimen('empty');
  try {
    const read = name => fs.readFileSync(path.join(project.output, name), 'utf8');
    assert.equal(JSON.parse(read('search/index.json')).documents.length, 0);
    assert.match(read('feed.html'), /No saved references yet/);
    assert.doesNotMatch(read('feed.html'), /class="journal-bookmark"/);
    assert.doesNotMatch(read('notes.html'), /class="journal-entry"/);
    assert.ok(fs.existsSync(path.join(project.output, 'index.html')));
  } finally {project.dispose();}
});

test('illustrated specimens share one row and one reading duration across routes', () => {
  const project = buildSpecimen('stress');
  try {
    let source;
    let minutes;
    for (const route of ['index.html', 'notes.html', 'tags/design.html']) {
      const html = fs.readFileSync(path.join(project.output, route), 'utf8');
      const entries = [...html.matchAll(/<article class="journal-entry journal-entry--illustrated"[^>]*>([\s\S]*?)<\/article>/g)];
      const row = entries.find(entry => entry[1].includes('Reading a small plot'))?.[1];
      assert.ok(row, route);
      assert.ok(row.indexOf('journal-entry-copy') < row.indexOf('journal-entry-visual'), route);
      const artwork = row.match(/<img src="([^"]+)"/)[1];
      const estimate = row.match(/aria-label="Estimated reading time: ([^"]+)"/)[1];
      source ??= artwork;
      minutes ??= estimate;
      assert.equal(artwork, source);
      assert.equal(estimate, minutes);
    }
    const article = fs.readFileSync(path.join(project.output, 'notes/illustrated-entry.html'), 'utf8');
    assert.ok(article.includes(source));
    assert.ok(article.includes(`aria-label="Estimated reading time: ${minutes}"`));
  } finally {project.dispose();}
});
