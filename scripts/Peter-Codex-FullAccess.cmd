@echo off
setlocal DisableDelayedExpansion
title Peter - Codex full access
chcp 65001 >nul
set "PYEXE=%LocalAppData%\Programs\Python\Python312\python.exe"
if not exist "%PYEXE%" set "PYEXE=python.exe"
"%PYEXE%" -I -X utf8 -c "import sys,pathlib;exec(pathlib.Path(sys.argv[1]).read_text(encoding='utf-8').split('\n# BEGIN PYTHON\n',1)[1])" "%~f0"
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" echo Configuration failed. Python 3.11 or newer is required.
echo.
pause
exit /b %RC%
# BEGIN PYTHON
import os, re, tempfile, tomllib
from datetime import datetime
from pathlib import Path

def main():
    home = Path(os.environ.get('CODEX_HOME') or Path.home()/'.codex').expanduser()
    if not home.is_absolute():
        raise ValueError('CODEX_HOME must be absolute.')
    path = home/'config.toml'
    print('설정 파일:', path)
    print('이 사용자 계정의 Codex 기본값을 변경합니다. 파일 및 네트워크 접근 제한이 해제됩니다.')
    if path.is_symlink():
        raise ValueError('연결된 파일은 변경하지 않습니다.')
    exists = path.exists()
    raw = path.read_bytes() if exists else b''
    text = raw.decode('utf-8-sig')
    current = tomllib.loads(text)
    target = dict(approval_policy='never', sandbox_mode='danger-full-access')
    if all(current.get(k)==v for k,v in target.items()):
        print('이미 전체 접근으로 설정되어 있습니다. 변경 사항이 없습니다.')
    else:
        nl = '\r\n' if '\r\n' in text else '\n'
        for key, val in target.items():
            if current.get(key)==val:
                continue
            if key not in current:
                text = f'{key} = "{val}"'+nl+text
                continue
            pattern = r"""(?m)^([ \t]*""" + key + r"""[ \t]*=[ \t]*)(?:"[^"\r\n]*"|'[^'\r\n]*')(?=[ \t]*(?:#.*)?\r?$)"""
            text, count = re.subn(pattern, lambda m: m[1]+f'"{val}"', text, count=1)
            if not count:
                raise ValueError('지원하지 않는 설정 형식입니다. 원본을 유지합니다.')
        if tomllib.loads(text) != current | target:
            raise ValueError('다른 설정이 바뀔 수 있어 중단했습니다.')
        home.mkdir(parents=True,exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=home,delete=False) as out:
            tmp = Path(out.name)
            out.write(text.encode('utf-8'))
        try:
            if exists:
                if path.read_bytes()!=raw:
                    raise ValueError('설정 파일이 변경되었습니다. 다시 실행해 주세요.')
                bak = home/('config.toml.'+datetime.now().strftime('%Y%m%d-%H%M%S-%f')+'.bak')
                with bak.open('xb') as f:
                    f.write(raw)
                print('이전 설정 백업:', bak)
                os.replace(tmp,path)
            else:
                tmp.rename(path)
        finally:
            tmp.unlink(missing_ok=True)
        print('설정 완료. Codex를 완전히 종료한 후 다시 열어 주세요.')
    for k,v in target.items():
        print(f'{k} = "{v}"')
    print('관리형 환경, 프로젝트, 브라우저 및 연결 앱의 별도 권한은 그대로 유지됩니다.')

try:
    main()
except Exception as error:
    print('오류:', error)
    sys.exit(1)
