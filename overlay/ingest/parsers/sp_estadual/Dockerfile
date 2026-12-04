FROM python:3.12-slim
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils tesseract-ocr tesseract-ocr-por fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir pillow==13.0.0 pypdf==7.2.0 jsonschema==4.25.1 PyYAML==6.0.3 pytest==8.4.2
WORKDIR /repo
ENV PYTHONPATH=/repo PYTHONDONTWRITEBYTECODE=1
COPY . /repo/overlay
