
db._useDatabase(DATABASE);
var cols = db._collections().filter(c => !c.name().startsWith("_"));
var out = {tables: [], links: [], graphs: []}, rels = [];
var PAIRS = [["from_id", "to_id"], ["from", "to"], ["source", "target"], ["source_id", "target_id"], ["src", "dst"]];
cols.forEach(c => {
  var n = c.name(), edge = c.type() === 3, count = c.count();
  var attrs = count ? db._query("FOR d IN @@c LIMIT 50 FOR a IN ATTRIBUTES(d, true) COLLECT name = a, " +
                                "type = TYPENAME(d[a]) WITH COUNT INTO k RETURN {name, type, k}", {"@c": n}).toArray() : [];
  out.tables.push({name: n, edge: edge, count: count, sampled: Math.min(count, 50), attrs: attrs});
  var names = attrs.map(a => a.name);
  var pair = edge ? ["_from", "_to"] : PAIRS.find(p => names.indexOf(p[0]) >= 0 && names.indexOf(p[1]) >= 0);
  if (pair || /^r_/.test(n)) rels.push({name: n, edge: edge, pair: pair || ["from_id", "to_id"], count: count});
});
rels.forEach(r => {
  if (r.edge && r.count) {
    r.ends = db._query("FOR e IN @@c LIMIT 200 COLLECT f = PARSE_IDENTIFIER(e._from).collection, " +
                       "t = PARSE_IDENTIFIER(e._to).collection RETURN [f, t]", {"@c": r.name}).toArray();
  } else if (r.count) {
    r.ids = db._query("FOR d IN @@c LIMIT 5 RETURN [d[@a], d[@b]]", {"@c": r.name, a: r.pair[0], b: r.pair[1]}).toArray();
  }
});
var wanted = [];
rels.forEach(r => (r.ids || []).forEach(p => p.forEach(v => { if (typeof v === "string" && wanted.indexOf(v) < 0) wanted.push(v); })));
var where = {};
if (wanted.length) cols.filter(c => c.type() !== 3 && !/^r_/.test(c.name()) && c.count()).forEach(c => {
  db._query("FOR d IN @@c FILTER d.id IN @ids OR d._key IN @ids RETURN d.id IN @ids ? d.id : d._key",
            {"@c": c.name(), ids: wanted}).toArray().forEach(v => { where[v] = c.name(); });
});
rels.forEach(r => {
  var pairs = r.ends || (r.ids || []).map(p => [where[p[0]], where[p[1]]]), seen = {};
  pairs.forEach(p => { if (p[0] && p[1] && !seen[p]) { seen[p] = 1;
    out.links.push({rel: r.name, from_attr: r.pair[0], to_attr: r.pair[1], from: p[0], to: p[1]}); } });
  if (!Object.keys(seen).length) out.links.push({rel: r.name, from_attr: r.pair[0], to_attr: r.pair[1], from: null, to: null});
});
try { out.graphs = require("@arangodb/general-graph")._listObjects().map(g => ({name: g._key, edges: g.edgeDefinitions})); } catch (e) {}
print(JSON.stringify(out));
