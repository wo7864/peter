"""가계부 화면 PNG를 PaddleOCR(한국어 인식 모델)로 읽어 쪽마다 줄 목록을 JSON으로 낸다.

사용: python ocr.py <배율> <png>...   (배율만큼 줄여서 원래 화면 크기로 읽는다)
"""

import json
import sys

import cv2
from rapidocr import LangRec, ModelType, OCRVersion, RapidOCR


def lines_of(engine, image):
    result = engine(image, use_cls=False)  # 방향 분류기는 짧은 금액 줄을 거꾸로 돌려 버린다.
    if result.txts is None:
        return []
    boxes = sorted(zip(result.boxes, result.txts), key=lambda item: item[0][0][1])
    rows, last = [], None
    for box, text in boxes:
        middle = (box[0][1] + box[2][1]) / 2
        height = box[2][1] - box[0][1]
        if last is not None and abs(middle - last) < height * 0.5:
            rows[-1].append((box[0][0], text))
        else:
            rows.append([(box[0][0], text)])
            last = middle
    return [" ".join(text for _, text in sorted(row)) for row in rows]


def main():
    scale = float(sys.argv[1])
    engine = RapidOCR(
        params={
            "Rec.lang_type": LangRec.KOREAN,
            "Rec.ocr_version": OCRVersion.PPOCRV5,
            "Rec.model_type": ModelType.MOBILE,
            "Global.log_level": "error",
        }
    )
    pages = []
    for path in sys.argv[2:]:
        image = cv2.imread(path)
        if scale > 1:
            image = cv2.resize(image, None, fx=1 / scale, fy=1 / scale, interpolation=cv2.INTER_AREA)
        pages.append(lines_of(engine, image))
    sys.stdout.reconfigure(encoding="utf-8")
    print(json.dumps(pages, ensure_ascii=False))


if __name__ == "__main__":
    main()
