; 卸载：先移除写进 Claude 设置里的 hooks，再删文件。升级安装时不动。
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\agentinsight.exe" --remove-hooks'
  ${EndIf}
!macroend
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$APPDATA\AgentInsight"
  ${EndIf}
!macroend
