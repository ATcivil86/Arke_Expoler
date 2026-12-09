---
default: patch
---

Deleting a folder with many subfolders for good, such as `node_modules`, is several times faster on an SSD: 60,000 files in 6,000 folders took 3 s instead of 21 on a test PC (#1032)

<!-- zh-TW -->
在 SSD 上永久刪除有很多子資料夾的資料夾（例如 `node_modules`）快了好幾倍：測試電腦上 6,000 個資料夾、60,000 個檔案從 21 秒降到 3 秒 (#1032)

<!-- zh-CN -->
在固态硬盘上永久删除有很多子文件夹的文件夹（例如 `node_modules`）快了好几倍：测试电脑上 6,000 个文件夹、60,000 个文件从 21 秒降到 3 秒 (#1032)
