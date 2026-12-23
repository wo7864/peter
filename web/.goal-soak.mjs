import { createServer } from 'vite'
import { spawn } from 'node:child_process'
const server = await createServer({server:{hmr:false,watch:null,port:15288,host:'127.0.0.1',strictPort:true}})
await server.listen()
const child = spawn(process.execPath,['node_modules/@playwright/test/cli.js','test','-c','.goal-soak.config.ts','--workers=2', ...process.argv.slice(2)],{stdio:'inherit',env:{...process.env,UI_PORT:'15288'}})
child.on('exit',async code=>{await server.close();process.exit(code??1)})

