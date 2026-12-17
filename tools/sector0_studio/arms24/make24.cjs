const fs=require('fs'),z=require('zlib');
process.chdir(__dirname);
const mod=process.env.SECTOR0_MODULES,es=require(mod+'/esbuild');
const read=f=>fs.readFileSync(f,'utf8').replace(/^\uFEFF/,'');
const items=JSON.parse(read('allitems.json'));
const db={...JSON.parse(read('./avatar.json')),items:['s0_pkm','s0_m249','s0_m240b','s0_rpk74','ak12_2023','s0_rift'].map(id=>items[id]),moves:JSON.parse(read('moves.json'))};
const js=es.buildSync({entryPoints:['lab.js'],nodePaths:[mod],bundle:true,minify:true,write:false,legalComments:'none',target:'es2022'}).outputFiles[0].text;
let html=read('lab.html').replace('@@DATA@@',()=>z.gzipSync(Buffer.from(JSON.stringify(db)),{level:6}).toString('base64')).replace('@@JS@@',()=>('/* Three.js\n'+read(mod+'/three/LICENSE')+'*/\n'+js.replaceAll('</script','<\\/script')));
fs.writeFileSync('../../outputs/Sector0-Handling.html',html);
console.log('bytes',Buffer.byteLength(html))
