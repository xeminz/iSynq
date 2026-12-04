# Brücke

Windows-Tray-App, die ein iPhone (Safari-PWA über HTTP im LAN) mit dem Laptop verbindet.

- `src/` – Tauri-Fenster-UI (Vanilla TypeScript, Vite)
- `src-tauri/` – Rust (Tauri v2, axum-Server in `src/server/`, Port 53317)
- `pwa/` – iPhone-Web-App (HTML/CSS/JS ES-Module, kein Build-Schritt; per rust-embed eingebettet)
- `docs/` – Dokumentation

## Entwicklung

    npm install
    npm run tauri dev

Hinweis: Liegt das Projekt in einem sehr tiefen Pfad, scheitert `link.exe` an MAX_PATH (LNK1104).
Dann `CARGO_TARGET_DIR` auf einen kurzen Pfad setzen, z. B. `C:\t\bruecke`.
