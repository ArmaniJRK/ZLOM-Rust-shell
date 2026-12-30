# rdza-build

RDZA provides a shared build interface through rdza build and rdza clean. Backends are auto-detected or selected with --system: COLA, Cargo, CMake, Make, npm, Python and Gradle/Kotlin.

COLA adds explicit lifecycle actions: deps, configure, build, test, check, install, package, clean and rebuild. Run them with the separate cola program: cola ACTION. See cola.md for the descriptor format, dependency declarations and examples.
