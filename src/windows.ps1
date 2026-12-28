$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
[Threading.Thread]::CurrentThread.CurrentCulture = [Globalization.CultureInfo]::InvariantCulture
"NODE|$env:COMPUTERNAME"
"CORES|$([Environment]::ProcessorCount)"
try {
  $os = Get-CimInstance Win32_OperatingSystem
  "RAM|$(($os.TotalVisibleMemorySize-$os.FreePhysicalMemory)/1MB)|$($os.TotalVisibleMemorySize/1MB)"
  $cpu = (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average
  "CPU|$cpu"
} catch { "CIM unavailable" }
if (Get-Command nvidia-smi.exe -CommandType Application -ErrorAction SilentlyContinue) {
  nvidia-smi.exe --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,power.draw,power.limit,temperature.gpu --format=csv,noheader,nounits | ForEach-Object {
    "GPU|$($_ -replace ',\s*','|')"
  }
}
foreach ($engine in 'docker','podman'){
  $exe = Get-Command "$engine.exe" -CommandType Application -ErrorAction SilentlyContinue
  if (!$exe) {continue}
  try {
    $items = & $exe.Source ps -a --no-trunc --format '{{.ID}}|{{.Names}}|{{.State}}'
    if ($LASTEXITCODE -ne 0) {throw 'ps failed'}
    "ENGINE|$engine"
    foreach($item in $items) {"BOX|$engine|$item"}
    if ($items -match '\|running$') {
      $fmt = if ($engine -eq 'docker') {'{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.MemPerc}}'} else {'{{.Name}}|{{.CPU}}|{{.MemUsage}}|{{.MemPerc}}'}
      & $exe.Source stats --no-stream --format $fmt | ForEach-Object {"CTR|$engine|$_"}
    }
  } catch { "ERR|$engine" }
}
exit 0
