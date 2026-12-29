# 悬浮窗整组进程 15 秒内的 CPU 和内存
$ids = @((Get-Process agentinsight | Select-Object -First 1).Id); $all = Get-CimInstance Win32_Process
do { $n = $ids.Count; $ids = @($ids + ($all | Where-Object { $ids -contains $_.ParentProcessId } | ForEach-Object ProcessId) | Select-Object -Unique) } while ($ids.Count -ne $n)
$a = @{}; Get-Process -Id $ids | ForEach-Object { $a[$_.Id] = $_.CPU }
Start-Sleep 15
$ps = Get-Process -Id $ids; $t = 0
foreach ($p in $ps) { $d = $p.CPU - $a[$p.Id]; $t += $d; $c = ($all | Where-Object ProcessId -eq $p.Id).CommandLine; $k = if ($c -match '--type=([\w-]+)') { $Matches[1] } else { $p.ProcessName }; '{0,-18} {1:N1}%' -f $k, ($d / 15 * 100) }
'合计单核 {0:N1}%（{1} 个逻辑核），专用内存 {2} MB' -f ($t / 15 * 100), $env:NUMBER_OF_PROCESSORS, [int](($ps | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB)
