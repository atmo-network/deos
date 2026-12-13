/* Compile the same source twice; member names alone do not describe the input. */
#ifndef FIXTURE_VALUE
#define FIXTURE_VALUE 7
#endif

int FIXTURE_NAME(void) { return FIXTURE_VALUE; }
