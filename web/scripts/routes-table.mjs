import {readFileSync,writeFileSync} from "node:fs";
import {fileURLToPath} from "node:url";
import {pages} from "../app/routes.ts";
const root=fileURLToPath(new URL("../..", import.meta.url));
export function table(){
 const source=readFileSync(root+"src/main.rs","utf8");
 const paths=Array.from(source.matchAll(/\.route\(\s*"([^"]+)"/g),m=>m[1]);
 if(!paths.includes("/api/{*path}"))throw Error("Missing API dispatcher");
 const rows=new Map();
 function add(path,file){rows.set(path,file)}
 for(const p of pages)add(p.path,"web/app/"+p.view);
 for(const p of ["/","/settings","/mail-setup"])add(p,"web/app/routes.ts");
 for(const path of paths)if(path!=="/api/{*path}")add(path,"src/main.rs");
 for(const row of readFileSync(root+"ROUTES.tsv","utf8").trim().split("\n").slice(1)){
  const [route,,scope]=row.split("\t");
  if(scope==="Missing"||scope==="Replacement")continue;
  const path=route.split(" ").at(-1);
  const file=/^\/api\/(callback|connect)$/.test(path)?"identity":/^\/api\/(login|setup)$/.test(path)?"auth":path.startsWith("/api/desk/")?"desk":path.startsWith("/api/admin/")?"channels":/^\/api\/agent\/(pair|enroll|probe|onboarding|handshake|listener)/.test(path)?"host":path.startsWith("/api/agent/")?"mail":"main";
  add(path,"src/"+file+".rs");
 }
 for(const op of ["overview","audit","create","rotate","revoke","archive","unarchive","alias","mail-counts-access","lease","takeover","bind","enable","disable","rekey","disconnect","reconcile"])
   add("/api/admin/"+op,["lease","takeover"].includes(op)?"src/auth.rs":"src/channels.rs");
 for(const op of ["info","telegram-update","receive","claim","finish"])add("/api/channel/"+op,"src/channels.rs");
 for(const op of ["peek/{id}","directory","export"])add("/api/agent/"+op,"src/mail.rs");
 add("/api/agent/events","src/store.rs");
 add("/api/security","src/main.rs");
 for(const op of ["handshake","authorization","listener"])add("/api/agent/"+op,"src/main.rs");
 add("/api/agent/enroll","src/desk.rs");
 for(const guide of ["agent-guide","host-guide","email-setup","notification-guide"])add("/"+guide+".md","web/public/"+guide+".md");
 return ["# OpenAgentInbox route map","","Paths identify the primary implementation. Axum dispatches requests through src/main.rs. ROUTES.tsv tracks legacy methods, partial support and omissions. Generated assets are omitted. Retired shell downloads and /clients/* return 410. Legacy query links redirect in the console to canonical paths.","","| Path | Implementation |","| --- | --- |",...[...rows].sort(([a],[b])=>a.localeCompare(b,"en")).map(([path,f])=>"| `"+path+"` | `"+f+"` |"),""].join("\n");
}
if(process.argv[1]===fileURLToPath(import.meta.url)){
 if(process.argv.includes("--check")){
  if(readFileSync(root+"ROUTES.md","utf8")!==table())throw Error("Stale ROUTES.md");
 }else writeFileSync(root+"ROUTES.md",table());
}
