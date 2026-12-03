---
default: patch
---

When a right-click menu takes more than 5 seconds to read, the log now says which step it is stuck at and which extensions are involved. A kind of item whose menu was given up on is no longer read in advance, so a hung extension doesn't hold up the next menu as well (#726)

<!-- zh-TW -->
右鍵選單讀取超過 5 秒時，記錄檔會寫出卡在哪個步驟、牽涉哪些擴充功能；讀取逾時而放棄的項目類型不再預先讀取，避免卡住的擴充功能連下一個選單也一起拖慢 (#726)

<!-- zh-CN -->
右键菜单读取超过 5 秒时，日志会写出卡在哪个步骤、涉及哪些扩展；读取超时而放弃的项目类型不再预先读取，避免卡住的扩展连下一个菜单也一起拖慢 (#726)
