---
default: patch
---

Running in the tray after the last window closes, Arke gives back the graphics memory, the idle thumbnail threads and free heap memory that window left behind, so it uses less memory while no window is open (#658)

<!-- zh-TW -->
關閉最後一個視窗、在系統匣執行時，Arke 會歸還該視窗留下的圖形記憶體、閒置的縮圖執行緒與堆積中的空閒記憶體，沒有開啟視窗時占用的記憶體更少 (#658)

<!-- zh-CN -->
关闭最后一个窗口、在系统托盘运行时，Arke 会归还该窗口留下的图形内存、空闲的缩略图线程与堆中的空闲内存，没有打开窗口时占用的内存更少 (#658)
