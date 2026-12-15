from typing import Mapping, Optional

__version__: str

class XsltError(ValueError): ...

class Stylesheet:
    @staticmethod
    def compile(
        xsl: str,
        *,
        allow_external_resources: bool = False,
        max_output_bytes: Optional[int] = None,
        max_recursion_depth: Optional[int] = None,
        resources: Optional[Mapping[str, str]] = None,
        base_uri: Optional[str] = None,
    ) -> "Stylesheet": ...
    @property
    def output_method(self) -> Optional[str]: ...
    def transform(
        self,
        xml: str,
        *,
        params: Optional[Mapping[str, str]] = None,
        resources: Optional[Mapping[str, str]] = None,
        base_uri: Optional[str] = None,
    ) -> str: ...
    def transform_to_bytes(
        self,
        xml: str,
        *,
        params: Optional[Mapping[str, str]] = None,
        resources: Optional[Mapping[str, str]] = None,
        base_uri: Optional[str] = None,
    ) -> bytes: ...

def transform(
    xsl: str,
    xml: str,
    *,
    params: Optional[Mapping[str, str]] = None,
    allow_external_resources: bool = False,
    max_output_bytes: Optional[int] = None,
    max_recursion_depth: Optional[int] = None,
    resources: Optional[Mapping[str, str]] = None,
    base_uri: Optional[str] = None,
) -> str: ...

def transform_to_bytes(
    xsl: str,
    xml: str,
    *,
    params: Optional[Mapping[str, str]] = None,
    allow_external_resources: bool = False,
    max_output_bytes: Optional[int] = None,
    max_recursion_depth: Optional[int] = None,
    resources: Optional[Mapping[str, str]] = None,
    base_uri: Optional[str] = None,
) -> bytes: ...

def eval_xpath(expr: str, xml: str) -> str: ...
