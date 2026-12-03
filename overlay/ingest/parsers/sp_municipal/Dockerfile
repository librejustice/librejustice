FROM python:3.12-slim
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils tesseract-ocr tesseract-ocr-por && rm -rf /var/lib/apt/lists/* && pip install --no-cache-dir pytest==8.4.2 PyYAML==6.0.3 jsonschema==4.25.1 pypdf==7.2.0
ENV PYTHONDONTWRITEBYTECODE=1
