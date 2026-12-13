# ProcDoze 1.0.0

Windows 11 x64 · 한국어 / English · 1 processor group · 1–64 logical CPUs

## 시작

일반 설치는 ProcDoze-1.0.0-win-x64.exe를 실행하세요. 시작 메뉴 또는 트레이에서 ProcDoze를 엽니다. 새 설치는 빈 규칙과 꺼진 ProBalance로 시작합니다. 기존 버전에서 업데이트하면 그 PC의 규칙을 이관합니다. 설치와 시스템 규칙 변경에는 관리자 승인이 필요합니다.

- **전체 / 제어 중 / 저장 규칙** 탭에서 목록을 바꿉니다. Ctrl+F는 검색, Ctrl·Shift+클릭은 여러 행 선택입니다. 열 끝을 끌어 너비를 바꾸고 제목을 끌어 순서를 바꿉니다. 프로세스 이름 열은 남은 폭을 사용합니다. 열 제목을 우클릭하면 열을 숨기거나 초기화합니다.
- 행을 클릭하면 목록만 잠시 멈춥니다. 로그, 검색, 빈 곳 또는 다른 창을 클릭하면 재개합니다. 직접 일시 정지한 경우에는 재개 버튼을 누릅니다. 로그 제목과 오른쪽 패널 경계를 끌어 크기를 조절합니다.
- **지금**은 실행 중인 PID에 한 번 적용합니다. **항상**은 같은 실행 파일 이름을 가진 모든 인스턴스에 적용하고 저장합니다. **이 경로에만 규칙 추가**로 만든 경로 규칙은 일치하는 파일에서 이름 규칙 전체에 우선합니다. 경로를 읽지 못하면 파일 이름 기준만 사용할 수 있습니다.
- CPU Sets는 선호 CPU, Affinity는 허용 범위입니다. 아래쪽 띠는 인접한 논리 CPU의 물리 코어 구분을 나타냅니다. CPU Sets는 전용 코어 예약이나 하드웨어 인터럽트 차단 기능을 제공하지 않습니다.
- 우선순위는 5단계입니다. 추가 정책에서 동적 Boost, 효율 모드(EcoQoS), I/O 우선순위를 지정합니다. EcoQoS는 실행 속도 정책만 변경합니다. 우선순위와 별도로 선택할 수 있습니다. I/O 제어는 Windows 버전과 권한에 따라 거부될 수 있습니다.
- CPU Sets와 Affinity 열에는 저장값이 표시됩니다. **속성 및 기록**에서 실제 값을 확인합니다. 코어는 적용한 정책을 약 1초마다 다시 읽습니다. 다른 프로그램이 변경한 값은 불일치로 표시합니다. 적용 실패 시 재시도 간격은 15초입니다. 해제할 때는 ProcDoze가 지정한 값이 유지된 항목만 복원합니다.
- 앱 종료는 일반 창 닫기를 요청합니다. 다시 시작은 기존 앱이 15초 안에 종료되면 실행 파일을 인수 없이 엽니다. 작업이 저장되지 않았으면 취소하세요.
- ProBalance는 활성 창, 직계 자식, 일부 시스템 프로세스, 제외 목록, 우선순위나 Boost를 지정한 프로세스를 건너뜁니다. 대상으로 선택된 보통 등급을 보통 미만으로 낮추고 동적 부스트를 일시 중지합니다. 활성 창이 되면 다음 검사에서 해제합니다. 게임별 제외는 해당 행에서 **ProBalance 제외**를 선택합니다.
- 속성의 조정 횟수와 누적 시간은 트레이가 수집한 기록 기준입니다. 코어는 최근 조정 이벤트 128건을 메모리에 보관합니다. 로그 창은 최근 100줄을 보여 줍니다. 파일 기록은 기본적으로 꺼져 있습니다. 켜면 1 MiB마다 교체하며 이전 파일 하나를 보관합니다. 로그에는 실행 파일 이름과 PID가 포함됩니다.
- 트레이의 **전체 제어 일시 중지**는 저장된 정책 적용과 자동 조정을 멈춥니다. **트레이 종료** 후에도 코어는 남고 활성 창 정보가 만료되면 자동 조정이 풀립니다. ProcessGovernor가 실행 중이면 중복 적용을 피하도록 제어를 대기합니다. 설치기는 Lasso 상태를 변경하지 않습니다.

## 설치 및 데이터

앱은 Program Files의 ProcDoze 폴더에 설치합니다. 시작 시 코어는 Windows 서비스로, 트레이는 일반 사용자 권한으로 실행됩니다. 시작 설정 변경은 다음 부팅부터 적용됩니다. 설정의 가져오기와 내보내기는 시스템 정책을 대상으로 합니다. 가져오기는 기존 규칙을 교체하며 직전 정책을 사용자 데이터 폴더의 before-import.json에 백업합니다.

시스템 규칙은 HKLM\Software\ProcDoze의 Config에, 화면 설정과 선택적 로그는 %LOCALAPPDATA%\ProcDoze에 저장합니다. 제거할 때는 Windows 설정의 설치된 앱에서 ProcDoze를 선택합니다. 사용자 데이터와 구버전의 백업은 보존합니다. 재설치 시 기존 규칙이 남아 있을 수 있습니다.

## English

Run **ProcDoze-1.0.0-win-x64.exe** and open ProcDoze from Start or the notification area. A clean install has no rules and leaves ProBalance off. Upgrades migrate local rules. No Process Lasso installation is required. A running ProcessGovernor puts control on standby.

- Click a row to edit it. Click elsewhere to resume the live list. Ctrl+F searches. Ctrl or Shift selects multiple rows. Drag a column header or its edge to reorder or resize. Right-click headers to show or hide columns. The first column fills the available space.
- Right-click a process. **Now** applies once to the selected process. **Always** saves a machine-wide policy by executable name. An exact path rule overrides the entire name rule when the path can be read. Saving machine settings requires administrator approval. CPU Sets indicate preferred processors. Affinity limits allowed processors.
- **More** controls dynamic priority boost, EcoQoS and I/O priority. EcoQoS is independent of CPU priority. I/O controls may be unavailable depending on OS and permissions. A saved priority or Boost policy excludes the process from ProBalance. Exclude games individually using the process menu.
- The CPU columns show saved rules. **Properties & history** shows current values and recent adjustments. The service checks managed handles about once a second. If an external program changes a setting, ProcDoze reports the mismatch. It restores only values it still owns. Failed assignments retry at 15-second intervals.
- Close app requests a normal window close. Restart waits up to 15 seconds and relaunches the executable without command-line arguments.
- The tray can pause all managed policies. The list pause button only freezes the list. Statistics cover observed events. Persistent logging is optional, rotates at 1 MiB and retains one previous file. The files include image names and PIDs.
- Export settings before switching PCs. Import validates CPU indices and replaces rules. The previous settings are backed up as before-import.json. Machine policies are in HKLM\Software\ProcDoze. View state and optional logs are in %LOCALAPPDATA%\ProcDoze. Use Windows Installed apps to uninstall. Existing configuration and backups are retained.
- The service starts at boot. The tray runs without administrator rights. Changes to automatic startup take effect on the next boot. A tray that has exited no longer supplies foreground updates, so ProBalance disengages.

Built with Rust, Win32 and Inno Setup. See NOTICES.txt for third-party notices.
