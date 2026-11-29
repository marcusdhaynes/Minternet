'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),path=require('node:path'),vm=require('node:vm');
const root=path.join(__dirname,'..');
const read=p=>fs.readFileSync(path.join(root,p),'utf8');
const model=require('../ui/tab-group-model.js');
test('group reorder preserves complete group membership and persisted ordering',()=>{
 const s=model.blank(),a=model.create(s,{name:'A'}),b=model.create(s,{name:'B'}),c=model.create(s,{name:'C'});
 model.assign(s,1,a.id);model.assign(s,2,b.id);model.assign(s,3,c.id);
 assert.equal(model.moveGroupRelative(s,c.id,a.id),true);
 assert.deepEqual(s.groups.map(g=>g.name),['C','A','B']);
 assert.equal(model.moveGroupRelative(s,c.id,b.id,true),true);
 assert.deepEqual(s.groups.map(g=>g.name),['A','B','C']);
 assert.equal(model.findTab(s,3).id,c.id);
 assert.deepEqual(model.hydrate(model.serialize(s)).groups.map(g=>g.name),['A','B','C']);
 assert.equal(model.moveGroupRelative(s,a.id,a.id),false);
});
test('chrome handlers parse and use scoped file drag and group gestures',()=>{
 const js=read('ui/tab-group-ui.js');
 new vm.Script(js);new vm.Script(read('ui/app.js'));new vm.Script(read('ui/find-page.js'));new vm.Script(read('ui/bookmark-ui.js'));
 assert.match(js,/externalFileTarget/);assert.match(js,/includes\('Files'\)/);
 assert.match(js,/tabStrip\.addEventListener\('drop'/);
 assert.match(js,/model\.moveGroupRelative/);
 assert.match(read('ui/app.js'),/reloadFeedbackUntil/);
 assert.doesNotMatch(read('ui/bookmark-ui.js'),/bookmark-folder-composite/);
 assert.match(read('native/desktop/src-tauri/src/main.rs'),/chrome\.set_focus\(\)/);
});

test('bookmark bar preserves icon footprint and outlines only folders',()=>{
 const css=read('ui/styles.css'),ui=read('ui/bookmark-ui.js');
 const rule=css.match(/\.bookmark-bar \.bookmark-item \.bookmark-emoji\{([^}]+)\}/)[1];
 assert.match(rule,/flex:0 0 18px!important;width:18px!important;min-width:18px!important/);
 assert.match(rule,/height:19px!important;margin:0!important;padding:0!important/);
 assert.match(rule,/outline:0!important/);
 assert.doesNotMatch(rule,/outline:1px/);
 assert.match(rule,/box-shadow:none!important;border-radius:0!important/);
 const folder=css.match(/\.bookmark-bar \.bookmark-item\[data-bookmark-kind="folder"\] \.bookmark-emoji\{([^}]+)\}/);
 assert.ok(folder,'folder-specific icon rule must exist');
 assert.match(folder[1],/outline:1px solid rgba\(205,169,90,\.55\)!important;outline-offset:-1px/);
 assert.match(folder[1],/border-radius:4px!important/);
 assert.match(css,/width:15px;height:15px/);
 assert.match(css,/width:16\.5px;height:16\.5px/);
 assert.doesNotMatch(css,/bookmark-folder-composite/);
 assert.match(ui,/el\.append\(iconNode\(item\)\)/);
});
