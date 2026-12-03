---
default: patch
---

Programs running as administrator (such as Task Manager's "Open file location") now open folders in Arke for every copy of Arke, not only an all-users install: turning on "Open folders in Arke" asks once for administrator approval, and Arke still runs as you. Declined, only those programs keep using File Explorer, and Settings offers "Fix" to ask again; turning the setting off removes it again (#451, #629)

<!-- zh-TW -->
以系統管理員執行的程式（例如工作管理員的「開啟檔案位置」）現在對每一份 Arke 都會在 Arke 開啟資料夾，不再只限為所有使用者安裝：開啟「用 Arke 開啟資料夾」時會請求一次系統管理員核准，Arke 仍以你的身分執行。若拒絕，只有這類程式繼續用檔案總管，設定裡可按「修正」再請求一次；關閉這個設定會一併移除 (#451, #629)

<!-- zh-CN -->
以管理员身份运行的程序（例如任务管理器的“打开文件所在的位置”）现在对每一份 Arke 都会在 Arke 中打开文件夹，不再只限为所有用户安装：开启“用 Arke 打开文件夹”时会请求一次管理员批准，Arke 仍以你的身份运行。若拒绝，只有这类程序继续使用文件资源管理器，设置里可按“修复”再请求一次；关闭这个设置会一并移除 (#451, #629)
