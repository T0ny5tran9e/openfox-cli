"""Sample Python file for extraction tests."""
import os
import sys
from pathlib import Path
from typing import List, Optional


class Animal:
    """Base class."""

    def __init__(self, name: str) -> None:
        self.name = name

    def speak(self) -> str:
        return f"{self.name} makes a sound"

    async def move(self, distance: float) -> None:
        await self._log(f"moved {distance}m")


class Dog(Animal):
    """Dog subclass."""

    def speak(self) -> str:
        return f"{self.name} barks"


def greet(animal: Animal) -> str:
    """Greet an animal."""
    return animal.speak()


COUNTER: int = 0
MAX_ITEMS: int = 100


async def fetch_data(url: str) -> Optional[dict]:
    """Fetch data from URL."""
    return await Path(url).read_text()
