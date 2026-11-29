'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path');
const css=fs.readFileSync(path.join(__dirname,'../ui/styles.css'),'utf8');
test('graphite finish is paint-only and preserves native toolbar geometry',()=>{
  const finish=css.slice(css.indexOf('/* Minternet 022 — graphite / amethyst finish.'));
  assert.ok(finish.startsWith('/* Minternet 022'));
  const rules=finish.replace(/\/\*[\s\S]*?\*\//g,'');
  assert.doesNotMatch(rules,/(?:^|[;{])\s*(?:height|width|min-height|min-width|max-height|max-width|padding(?:-[a-z]+)?|margin(?:-[a-z]+)?|gap|display|position|flex(?:-[a-z]+)?|transform|animation|backdrop-filter|filter|pointer-events)\s*:/m);
  assert.match(rules,/\.tab\.selected:not\(\.group-member\):not\(\.private-tab\):not\(\.tor-tab\):not\(\.unloaded-tab\):not\(\.secret-tab\)/);
  assert.match(rules,/\.bookmark-bar\s*\{[^}]*background:linear-gradient/);
  assert.doesNotMatch(rules,/\.bookmark-emoji/);
  assert.match(css,/\.bookmark-bar \.bookmark-item\[data-bookmark-kind="folder"\] \.bookmark-emoji\{[^}]*outline:1px solid rgba\(205,169,90,\.55\)!important;outline-offset:-1px/);
  assert.match(css,/\.bookmark-bar \.bookmark-item \.bookmark-emoji\{[^}]*outline:0!important/);
  assert.match(css,/--chrome-height: 52px/);
  assert.match(css,/:root\.has-bookmarks\.find-open\{--chrome-height:96px;/);
});
