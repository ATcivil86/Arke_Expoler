---
default: patch
---

Arke no longer runs wsl.exe to list WSL distros in the sidebar; it reads them from the registry, which some antivirus programs flagged and which could take seconds (#734)

<!-- zh-TW -->
Arke 不再執行 wsl.exe 來列出側邊欄的 WSL 發行版，改讀登錄檔；原本的做法會被部分防毒軟體誤判，也可能要花好幾秒 (#734)

<!-- zh-CN -->
Arke 不再运行 wsl.exe 来列出侧边栏的 WSL 发行版，改读注册表；原来的做法会被部分杀毒软件误判，也可能要花好几秒 (#734)
