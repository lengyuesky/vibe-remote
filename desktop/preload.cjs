const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('desktop', {
  platform: process.platform,
  snapshot: () => ipcRenderer.invoke('snapshot'),
  onChange: callback => {
    const listener = (_event, state) => callback(state)
    ipcRenderer.on('change', listener)
    return () => ipcRenderer.removeListener('change', listener)
  },
  preview: text => ipcRenderer.invoke('preview', text),
  folders: () => ipcRenderer.invoke('folders'),
  connect: options => ipcRenderer.invoke('connect', options),
  configure: options => ipcRenderer.invoke('configure', options),
  start: () => ipcRenderer.invoke('start'),
  stop: () => ipcRenderer.invoke('stop'),
  refresh: () => ipcRenderer.invoke('refresh'),
  openWorkbench: () => ipcRenderer.invoke('open-workbench'),
  copyFingerprint: () => ipcRenderer.invoke('copy-fingerprint'),
  quit: () => ipcRenderer.send('quit'),
})
