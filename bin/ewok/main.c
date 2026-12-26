/* main.c — Entry point for /bin/ewok (and hardlinked BusyBox aliases). */
#include "ewok.h"

int main(int argc, char** argv) {
    return ewok_dispatch(argc, argv);
}
