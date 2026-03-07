#!/usr/bin/env python3
"""
동영상 파일에서 오디오를 추출하고 한국어로 전사하는 프로그램.
사용법: python transcribe.py 동영상파일명.mp4
"""

import sys
import os
import subprocess
import tempfile
from pathlib import Path


def check_dependencies():
    """ffmpeg 설치 여부 확인"""
    try:
        subprocess.run(
            ["ffmpeg", "-version"],
            capture_output=True,
            check=True,
        )
    except (subprocess.CalledProcessError, FileNotFoundError):
        print("오류: ffmpeg가 설치되어 있지 않습니다.")
        print("설치 방법: sudo apt install ffmpeg  (Ubuntu/Debian)")
        print("           brew install ffmpeg       (macOS)")
        sys.exit(1)

    try:
        import whisper  # noqa: F401
    except ImportError:
        print("오류: openai-whisper 패키지가 설치되어 있지 않습니다.")
        print("설치 방법: pip install openai-whisper")
        sys.exit(1)


def extract_audio(video_path: Path, audio_path: Path) -> None:
    """ffmpeg를 사용해 동영상에서 오디오를 추출한다."""
    print(f"오디오 추출 중: {video_path.name}")
    result = subprocess.run(
        [
            "ffmpeg",
            "-i", str(video_path),
            "-vn",                # 비디오 스트림 제거
            "-acodec", "pcm_s16le",  # Whisper 권장 포맷
            "-ar", "16000",       # 샘플링 레이트 16kHz
            "-ac", "1",           # 모노 채널
            "-y",                 # 기존 파일 덮어쓰기
            str(audio_path),
        ],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        print("ffmpeg 오류:")
        print(result.stderr)
        sys.exit(1)
    print("오디오 추출 완료.")


def transcribe_audio(audio_path: Path, model_name: str = "medium") -> str:
    """Whisper를 사용해 오디오를 한국어로 전사한다."""
    import whisper

    print(f"Whisper 모델 로딩 중: {model_name}")
    print("(처음 실행 시 모델 다운로드로 시간이 걸릴 수 있습니다)")
    model = whisper.load_model(model_name)

    print("전사 중...")
    result = model.transcribe(
        str(audio_path),
        language="ko",
        verbose=False,
    )
    return result["text"]


def save_transcript(text: str, output_path: Path) -> None:
    """전사 결과를 텍스트 파일로 저장한다."""
    output_path.write_text(text.strip(), encoding="utf-8")
    print(f"전사 결과 저장 완료: {output_path}")


def main():
    if len(sys.argv) < 2:
        print("사용법: python transcribe.py 동영상파일명.mp4 [모델명]")
        print()
        print("모델 옵션 (정확도 순, 클수록 느림):")
        print("  tiny, base, small, medium(기본값), large")
        sys.exit(1)

    video_path = Path(sys.argv[1])
    model_name = sys.argv[2] if len(sys.argv) > 2 else "medium"

    if not video_path.exists():
        print(f"오류: 파일을 찾을 수 없습니다 — {video_path}")
        sys.exit(1)

    check_dependencies()

    output_path = video_path.with_suffix(".txt")

    with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as tmp:
        audio_path = Path(tmp.name)

    try:
        extract_audio(video_path, audio_path)
        text = transcribe_audio(audio_path, model_name)
        save_transcript(text, output_path)

        print()
        print("=== 전사 결과 미리보기 (처음 200자) ===")
        print(text[:200].strip())
        if len(text) > 200:
            print("...")
    finally:
        if audio_path.exists():
            audio_path.unlink()


if __name__ == "__main__":
    main()
