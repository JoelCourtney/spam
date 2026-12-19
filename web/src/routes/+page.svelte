<script lang="ts">
	import { onMount } from "svelte";
	import StoryEditor from "./StoryEditor.svelte";

	let storiesPromise: Promise<any>;
	function getStories() {
		storiesPromise = fetch("/api/list", {method: "POST"}).then(r => r.json());
	}

	let selected: string | undefined = undefined;

	// Whether the server has a SPAM_DIR (undefined while checking).
	let spamDirSet: boolean | undefined = undefined;
	let spamDirInput = "";
	let spamDirError: string | undefined = undefined;

	onMount(() => {
		fetch("/api/spam_dir", {method: "POST"})
			.then(r => r.json())
			.then(dir => spamDirSet = dir !== null);
	});

	async function setSpamDir() {
		if (spamDirInput.trim() === "") return;
		const res = await fetch("/api/spam_dir/set", {
			method: "POST",
			headers: {
				'Accept': 'application/json',
				'Content-Type': 'application/json'
			},
			body: JSON.stringify(spamDirInput)
		});
		if (res.ok) {
			spamDirSet = true;
		} else if (res.status === 409) {
			// Already set (e.g. from another tab); just continue.
			spamDirSet = true;
		} else {
			spamDirError = await res.text();
		}
	}

	$: if (selected === undefined && spamDirSet) {
		getStories();
		newStoryTitle = "";
		obsidianPath = "";
		obsidianError = undefined;
	}

	let newStoryTitle = "";

	async function newStory() {
		await fetch("/api/new", {
			method: "POST",
			headers: {
				'Accept': 'application/json',
				'Content-Type': 'application/json'
			},
			body: JSON.stringify(newStoryTitle)
		});
		selected = newStoryTitle;
	}

	let obsidianPath = "";
	let obsidianError: string | undefined = undefined;

	async function openFromObsidian() {
		if (obsidianPath.trim() === "") return;
		const res = await fetch("/api/new_obsidian", {
			method: "POST",
			headers: {
				'Accept': 'application/json',
				'Content-Type': 'application/json'
			},
			body: JSON.stringify(obsidianPath)
		});
		if (res.ok) {
			selected = await res.json();
		} else {
			obsidianError = await res.text();
		}
	}
</script>

<svelte:head>
	<title>{selected == undefined ? "Home" : selected}</title>
	<meta name="description" content="Svelte demo app" />
</svelte:head>

<div class="container-fluid h-100 montserrat-regular">
	{#if selected == undefined}
        <div class="row justify-content-center align-items-center h-25">
			<div class="col-9">
				<h1 class="display-1">
					commence spam
				</h1>
			</div>
		</div>
		{#if spamDirSet === undefined}
			<h2>connecting...</h2>
		{:else if !spamDirSet}
			<div class="row h-75 justify-content-center">
				<div class="col-9">
					<h2>where is your spam?</h2>
					<p class="text-muted">SPAM_DIR isn't set. Enter the directory containing <code>stories/</code>; it's used until the server restarts.</p>
					<div class="input-group">
						<div class="form-floating">
							<input type="text" placeholder="path" class="form-control" id="spam-dir" bind:value={spamDirInput} autocomplete="off" on:input={() => spamDirError = undefined} on:keydown={(e) => { if (e.key === "Enter") setSpamDir(); }}>
							<label for="spam-dir">SPAM_DIR path from ~ (e.g. spam)</label>
						</div>
						<button class="btn btn-outline-primary" type="button" on:click={setSpamDir}>continue</button>
					</div>
					{#if spamDirError !== undefined}
						<div class="text-danger small pt-1">{spamDirError}</div>
					{/if}
				</div>
			</div>
		{:else}
		{#await storiesPromise}
			<h2>connecting...</h2>
		{:then stories} 
			<div class="row h-75 justify-content-center">
				<div class="col-5">
					<h2>choose a story</h2>
					<div class="list-group list-group-flush">
						{#each stories as story}
							<button class="list-group-item list-group-item-action" on:click={() => selected = story}>{story}</button>
						{/each}
					</div>
				</div>
				<div class="col-4">
					<div class="row">
						<h2>new story</h2>
					</div>
					<div class="row">
						<div class="input-group">
							<div class="form-floating">
								<input type="text" placeholder="title" class="form-control" aria-describedby="button-addon2" id="new-title" bind:value={newStoryTitle} autocomplete="off" on:change={newStory}>
								<label for="new-title">title</label>
							</div>
							<button class="btn btn-outline-primary" type="button" id="button-addon2" on:click={newStory}>create</button>
						</div>
					</div>
					<div class="row pt-4">
						<h2>open from obsidian</h2>
					</div>
					<div class="row">
						<div class="input-group">
							<div class="form-floating">
								<input type="text" placeholder="path" class="form-control" id="obsidian-path" bind:value={obsidianPath} autocomplete="off" on:input={() => obsidianError = undefined} on:keydown={(e) => { if (e.key === "Enter") openFromObsidian(); }}>
								<label for="obsidian-path">path from ~ (e.g. vault/story.md)</label>
							</div>
							<button class="btn btn-outline-primary" type="button" on:click={openFromObsidian}>open</button>
						</div>
						{#if obsidianError !== undefined}
							<div class="text-danger small pt-1">{obsidianError}</div>
						{/if}
					</div>
				</div>
			</div>
		{/await}
		{/if}
	{:else}
		<StoryEditor bind:title={selected} />
	{/if}
</div>

<style>
	input#new-title, input#obsidian-path, input#spam-dir {
		box-shadow: none !important;
	}
</style>
