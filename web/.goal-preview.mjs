import { preview } from 'vite'
import { spawn } from 'node:child_process'
const server = await preview({build:{outDir:'test-results/goal-release'},preview:{port:15286,host:'127.0.0.1',strictPort:true}})
const child = spawn(process.execPath,['node_modules/@playwright/test/cli.js','test','-c','.goal-review.config.ts','--workers=2', ...process.argv.slice(2)],{stdio:'inherit',env:{...process.env,UI_PORT:'15286'}})
child.on('exit',async code=>{await server.close();process.exit(code??1)})

